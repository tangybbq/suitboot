// SPDX-License-Identifier: Apache-2.0

//! The envelope and the manifest of SUIT.
//!
//! Only what the loader can act on is accepted. Nothing is skipped because it is
//! not known: every key and command has to be one of those below. So nothing
//! here recurses, and a count that is too large ends where the data does.
//!
//! All offsets are from the beginning of the image. They stay right when a swap
//! moves it.
//!
//! The numbers are from appendix A of draft-ietf-suit-manifest-38. The one for
//! set-version is from draft-ietf-suit-update-management-17, and those of COSE
//! are from RFC 9052, 9053 and 9864.

use super::cbor::{Cbor, Head, Range, require};
use crate::command::{Command, PRIMARY, Parameters, Sequence};
use crate::digest::Digest;
use crate::error::Error;
use crate::flash::Flash;
use crate::image::ImageView;

const ENVELOPE_TAG: u64 = 107;
const AUTHENTICATION: u64 = 2;
const MANIFEST: u64 = 3;

const SIGN1_TAG: u64 = 18;
const ALGORITHM: u64 = 1;
const KEY_ID: u64 = 4;
/// ESP256, which is -9.
const ESP256: Head = Head::Negative(8);
/// SHA-256, which is -16.
const SHA256: Head = Head::Negative(15);
pub(crate) const SHA256_SIZE: u32 = 32;
/// The key ID is the SHA-256 of the key.
pub(crate) const KEY_ID_SIZE: u32 = 32;
/// The two numbers of a signature with P-256.
pub(crate) const SIGNATURE_SIZE: u32 = 64;

/// The members of a manifest.
const MANIFEST_VERSION: u64 = 1;
const SEQUENCE_NUMBER: u64 = 2;
const COMMON: u64 = 3;
const SET_VERSION: u64 = 6;
const VALIDATE: u64 = 7;
const INVOKE: u64 = 9;
const PAYLOAD_FETCH: u64 = 16;
const INSTALL: u64 = 20;

/// The members of the common part.
const COMPONENTS: u64 = 2;
const SHARED_SEQUENCE: u64 = 4;

const CONDITION_IMAGE_MATCH: u64 = 3;
const DIRECTIVE_SET_COMPONENT_INDEX: u64 = 12;
const DIRECTIVE_OVERRIDE_PARAMETERS: u64 = 20;
const DIRECTIVE_INVOKE: u64 = 23;
const DIRECTIVE_SWAP: u64 = 31;

const PARAMETER_IMAGE_DIGEST: u64 = 3;
const PARAMETER_IMAGE_SIZE: u64 = 14;
const PARAMETER_SOURCE_COMPONENT: u64 = 22;

/// The most that a reporting policy can be. It has four flags.
const REPORT_ALL: u64 = 15;

/// Where the parts of an envelope are.
///
/// Opening one does not check the signature, or that the digest is that of the
/// manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Envelope {
    /// The `SUIT_Digest`, which is the payload that is signed.
    pub(crate) digest: Range,
    /// The 32 bytes of SHA-256 in it.
    pub(crate) digest_bytes: Range,
    /// The protected header, which is signed as well. It says that the algorithm
    /// is ESP256, and nothing else.
    pub(crate) protected: Range,
    /// The 32 bytes that say which key it is signed with.
    pub(crate) key_id: Range,
    /// The 64 bytes of the signature.
    pub(crate) signature: Range,
    /// The manifest with the head of its byte string. The digest is that of
    /// this.
    pub(crate) hashed: Range,
    /// The manifest itself.
    pub(crate) manifest: Range,
}

impl Envelope {
    /// Read the envelope that has to fill this range of the image. Of the
    /// manifest, this only finds where it is.
    pub(crate) fn open(
        devices: &[&mut dyn Flash],
        image: &ImageView<'_>,
        range: Range,
    ) -> Result<Self, Error> {
        let mut envelope = Cbor::new(devices, image, range);
        envelope.expect(&[
            Head::Tag(ENVELOPE_TAG),
            Head::Map(2),
            Head::Uint(AUTHENTICATION),
        ])?;
        let authentication = envelope.bytes()?;
        envelope.expect(&[Head::Uint(MANIFEST)])?;
        // The manifest is the last member, so it is all that is left.
        let hashed = envelope.rest();
        let manifest = envelope.bytes()?;
        envelope.end()?;

        let mut authentication = envelope.within(authentication);
        authentication.expect(&[Head::Array(2)])?;
        let digest = authentication.bytes()?;
        let sign1 = authentication.bytes()?;
        authentication.end()?;

        let digest_bytes = open_digest(envelope.within(digest))?;

        let mut sign1 = envelope.within(sign1);
        sign1.expect(&[Head::Tag(SIGN1_TAG), Head::Array(4)])?;
        let protected = sign1.bytes()?;
        let mut header = envelope.within(protected);
        header.expect(&[Head::Map(1), Head::Uint(ALGORITHM), ESP256])?;
        header.end()?;
        sign1.expect(&[Head::Map(1), Head::Uint(KEY_ID)])?;
        let key_id = sign1.bytes_of(KEY_ID_SIZE)?;
        // The payload is not here, but is the digest above.
        sign1.expect(&[Head::NULL])?;
        let signature = sign1.bytes_of(SIGNATURE_SIZE)?;
        sign1.end()?;

        Ok(Envelope {
            digest,
            digest_bytes,
            protected,
            key_id,
            signature,
            hashed,
            manifest,
        })
    }
}

/// What a manifest has, apart from its commands, and where those are.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Manifest {
    sequence_number: u64,
    /// How many components it has, which is one or two.
    components: u32,
    shared: Range,
    install: Option<Range>,
    validate: Option<Range>,
    invoke: Option<Range>,
}

impl Manifest {
    /// Read the manifest that has to fill this range of the image.
    ///
    /// The sequences are only read by [`Commands::next`], so what is wrong in
    /// one is found there.
    pub(crate) fn open(
        devices: &[&mut dyn Flash],
        image: &ImageView<'_>,
        range: Range,
    ) -> Result<Self, Error> {
        let mut cbor = Cbor::new(devices, image, range);
        // These three are required, and have the lowest keys.
        let count = cbor.map()?;
        require(count >= 3)?;
        cbor.expect(&[
            Head::Uint(MANIFEST_VERSION),
            Head::Uint(1),
            Head::Uint(SEQUENCE_NUMBER),
        ])?;
        let sequence_number = cbor.uint()?;
        cbor.expect(&[Head::Uint(COMMON)])?;
        let common = cbor.bytes()?;
        let (components, shared) = read_common(cbor.within(common))?;

        let mut manifest = Manifest {
            sequence_number,
            components,
            shared,
            install: None,
            validate: None,
            invoke: None,
        };
        let mut last = COMMON;
        for _ in 3..count {
            let key = next_key(&mut cbor, &mut last)?;
            let value = cbor.bytes()?;
            require(value.len() != 0)?;
            match key {
                SET_VERSION => check_version(cbor.within(value))?,
                VALIDATE => manifest.validate = Some(value),
                INVOKE => manifest.invoke = Some(value),
                // This is for what downloads the image, and is not run here.
                PAYLOAD_FETCH => {}
                INSTALL => manifest.install = Some(value),
                _ => return Err(Error::NotAuthenticated),
            }
        }
        cbor.end()?;
        Ok(manifest)
    }

    /// The number that is higher in a newer manifest.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "there is no rollback protection yet")
    )]
    pub(crate) fn sequence_number(&self) -> u64 {
        self.sequence_number
    }

    /// How many components it has.
    #[cfg_attr(not(test), expect(dead_code, reason = "only the tests need this"))]
    pub(crate) fn components(&self) -> u32 {
        self.components
    }

    /// Start a sequence. If the manifest does not have it, this has no commands,
    /// and not the shared ones either.
    pub(crate) fn commands(&self, sequence: Sequence) -> Commands {
        let then = match sequence {
            Sequence::Install => self.install,
            Sequence::Validate => self.validate,
            Sequence::Invoke => self.invoke,
        };
        Commands {
            components: self.components,
            needs_index: self.components == 1,
            current: then.map(|_| self.shared),
            left: 0,
            then,
        }
    }
}

/// The place in a sequence, which starts with the shared one.
///
/// This only has offsets in the image, so it still holds after the image was
/// moved.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Commands {
    /// How many components the manifest has.
    components: u32,
    /// Whether the only component still has to be chosen, as the manifest does
    /// not have to do it.
    needs_index: bool,
    /// What has not been read yet of the sequence that this is in.
    current: Option<Range>,
    /// How many commands are left there, or 0 if it has not been started.
    left: u32,
    /// The sequence that comes after it.
    then: Option<Range>,
}

impl Commands {
    /// The next command, or `None` at the end of the sequence. The image is the
    /// one that has the manifest, wherever that is now.
    pub(crate) fn next(
        &mut self,
        devices: &[&mut dyn Flash],
        image: &ImageView<'_>,
    ) -> Result<Option<Command>, Error> {
        let Some(current) = self.current else {
            return Ok(None);
        };
        if self.needs_index {
            self.needs_index = false;
            return Ok(Some(Command::SetComponentIndex(PRIMARY)));
        }
        let mut cbor = Cbor::new(devices, image, current);
        let is_first = self.left == 0;
        let mut left = self.left;
        if is_first {
            // Each command has one argument.
            let count = cbor.array()?;
            require(count != 0 && count % 2 == 0)?;
            left = count / 2;
        }
        let command = read_command(&mut cbor, self.components)?;
        if is_first && self.components > 1 {
            // This is a requirement of the draft, at the end of section 6.2.
            require(matches!(
                command,
                Command::SetComponentIndex(_) | Command::SetAllComponents
            ))?;
        }
        left -= 1;
        if left == 0 {
            cbor.end()?;
            self.current = self.then.take();
        } else {
            self.current = Some(cbor.rest());
        }
        self.left = left;
        Ok(Some(command))
    }
}

/// Read a `SUIT_Digest`, and give where its bytes are.
fn open_digest(mut cbor: Cbor<'_, '_>) -> Result<Range, Error> {
    cbor.expect(&[Head::Array(2), SHA256])?;
    let bytes = cbor.bytes_of(SHA256_SIZE)?;
    cbor.end()?;
    Ok(bytes)
}

/// Read a key of a map, which has to be higher than the last one.
fn next_key(cbor: &mut Cbor<'_, '_>, last: &mut u64) -> Result<u64, Error> {
    let key = cbor.uint()?;
    require(key > *last)?;
    *last = key;
    Ok(key)
}

/// Give the number of components, and the shared sequence.
fn read_common(mut cbor: Cbor<'_, '_>) -> Result<(u32, Range), Error> {
    cbor.expect(&[Head::Map(2), Head::Uint(COMPONENTS)])?;
    let components = cbor.array()?;
    require(components == 1 || components == 2)?;
    for slot in 0..components {
        // The first part is the number of the image, and there is only one.
        cbor.expect(&[Head::Array(2)])?;
        let image = cbor.byte()?;
        let name = cbor.byte()?;
        require(image == 0 && u32::from(name) == slot)?;
    }
    cbor.expect(&[Head::Uint(SHARED_SEQUENCE)])?;
    let shared = cbor.bytes()?;
    cbor.end()?;
    Ok((components, shared))
}

/// Check the version of the image, which is not used yet. Any number of integers
/// is allowed.
fn check_version(mut cbor: Cbor<'_, '_>) -> Result<(), Error> {
    let count = cbor.array()?;
    require(count != 0)?;
    for _ in 0..count {
        let part = cbor.head()?;
        require(matches!(part, Head::Uint(_) | Head::Negative(_)))?;
    }
    cbor.end()
}

fn read_command(cbor: &mut Cbor<'_, '_>, components: u32) -> Result<Command, Error> {
    let command = match cbor.uint()? {
        DIRECTIVE_SET_COMPONENT_INDEX => {
            return match cbor.head()? {
                Head::Uint(index) if index < u64::from(components) => {
                    Ok(Command::SetComponentIndex(index as u32))
                }
                // All of them are the ones that the manifest has.
                Head::TRUE if components == 1 => Ok(Command::SetComponentIndex(PRIMARY)),
                Head::TRUE => Ok(Command::SetAllComponents),
                _ => Err(Error::NotAuthenticated),
            };
        }
        DIRECTIVE_OVERRIDE_PARAMETERS => {
            return read_parameters(cbor, components).map(Command::OverrideParameters);
        }
        CONDITION_IMAGE_MATCH => Command::ImageMatch,
        DIRECTIVE_SWAP => Command::Swap,
        DIRECTIVE_INVOKE => Command::Invoke,
        _ => return Err(Error::NotAuthenticated),
    };
    // What to report, which the loader does not do.
    require(cbor.uint()? <= REPORT_ALL)?;
    Ok(command)
}

fn read_parameters(cbor: &mut Cbor<'_, '_>, components: u32) -> Result<Parameters, Error> {
    let count = cbor.map()?;
    require(count != 0)?;
    let mut parameters = Parameters::default();
    // No parameter has this as its key.
    let mut last = 0;
    for _ in 0..count {
        match next_key(cbor, &mut last)? {
            PARAMETER_IMAGE_DIGEST => {
                let digest = cbor.bytes()?;
                let bytes = open_digest(cbor.within(digest))?;
                parameters.image_digest = Some(Digest::Sha256(cbor.read(bytes)?));
            }
            PARAMETER_IMAGE_SIZE => parameters.image_size = Some(cbor.uint32()?),
            PARAMETER_SOURCE_COMPONENT => {
                let source = cbor.uint32()?;
                require(source < components)?;
                parameters.source_component = Some(source);
            }
            _ => return Err(Error::NotAuthenticated),
        }
    }
    Ok(parameters)
}
