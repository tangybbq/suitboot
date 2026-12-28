// SPDX-License-Identifier: Apache-2.0

//! A third reader of whole images, to compare the bootloader with.
//!
//! It shares no code with the bootloader, and is written from the documents: the
//! layout is that of `docs/suit/design-embedded-suit.md`, and what is signed is from
//! RFC 9052, section 4.4. `reference` reads the envelope, with a library for CBOR. What
//! the commands do is from section 6.4 of draft-ietf-suit-manifest-38, with what
//! `docs/commands.md` says that the executor refuses.
//!
//! It has all of the image in memory, and takes each part from there.

use minicbor::Encoder;
use p256::ecdsa::signature::hazmat::PrehashVerifier;
use p256::ecdsa::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};

use reference::Command;

#[allow(dead_code)]
#[path = "../suit/reference.rs"]
pub mod reference;

/// A key, and where the images that it signs have their body.
pub struct Trusted {
    /// The SPKI structure, in DER.
    pub spki: Vec<u8>,
    pub header_size: u32,
}

impl Trusted {
    fn key(&self) -> VerifyingKey {
        // The point is the last part of the structure, and has 65 bytes.
        let point = &self.spki[self.spki.len() - 65..];
        VerifyingKey::from_sec1_bytes(point).expect("the key should be valid")
    }
}

/// The commands of a sequence, and whether they are all of them. If not, there is a
/// mistake after these.
pub type Commands = (Vec<Command>, bool);

/// An image with a good signature.
#[derive(Debug)]
pub struct Image {
    pub header_size: u32,
    pub body: Vec<u8>,
    /// Where the envelope ends.
    pub size: u32,
    pub sequence_number: u64,
    pub install: Commands,
    pub validate: Commands,
    pub invoke: Commands,
}

/// Take a number from the front.
fn take_u32(data: &mut &[u8]) -> Option<u32> {
    let (number, rest) = data.split_first_chunk::<4>()?;
    *data = rest;
    Some(u32::from_le_bytes(*number))
}

/// The `Sig_structure`, for a signature in a `COSE_Sign1` without external data.
fn sig_structure(protected: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut encoder = Encoder::new(Vec::new());
    encoder.array(4).unwrap();
    encoder.str("Signature1").unwrap();
    encoder.bytes(protected).unwrap();
    encoder.bytes(&[]).unwrap();
    encoder.bytes(payload).unwrap();
    encoder.into_writer()
}

/// Read an image, and check all but the digest of its body.
pub fn read(image: &[u8], trusted: &[Trusted]) -> Option<Image> {
    let mut header = image;
    if take_u32(&mut header)? != 0x96f3_b83e {
        return None;
    }
    let header_size = take_u32(&mut header)?;
    let body_size = take_u32(&mut header)?;
    if body_size == 0 {
        return None;
    }
    let (_, rest) = image.split_at_checked(header_size as usize)?;
    let (body, mut rest) = rest.split_at_checked(body_size as usize)?;
    if take_u32(&mut rest)? != 0x5449_5553 {
        return None;
    }
    let envelope_size = take_u32(&mut rest)? as usize;
    let envelope = rest.get(..envelope_size)?;

    let parts = reference::read_envelope(envelope)?;
    let kid = &envelope[parts.kid];
    let trusted = (trusted.iter()).find(|it| Sha256::digest(&it.spki)[..] == *kid)?;
    // It is not enough that everything is there. It has to be where it was linked for.
    if header_size != trusted.header_size {
        return None;
    }
    let signed = sig_structure(&envelope[parts.protected], &envelope[parts.digest]);
    let signature = Signature::from_slice(&envelope[parts.signature]).ok()?;
    let key = trusted.key();
    (key.verify_prehash(&Sha256::digest(signed), &signature)).ok()?;
    if Sha256::digest(&envelope[parts.wrapped])[..] != envelope[parts.digest_bytes] {
        return None;
    }

    let manifest = reference::read_manifest(envelope, parts.manifest)?;
    let commands = |own| reference::commands(envelope, &manifest, own);
    Some(Image {
        header_size,
        body: body.to_vec(),
        sequence_number: manifest.sequence_number,
        size: (image.len() - rest.len() + envelope_size) as u32,
        install: commands(&manifest.install),
        validate: commands(&manifest.validate),
        invoke: commands(&manifest.invoke),
    })
}

/// The parameters of a component.
#[derive(Clone, Copy, Default)]
struct Parameters {
    digest: Option<[u8; 32]>,
    size: Option<u32>,
    source: Option<u32>,
}

/// What a sequence did.
#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    /// It is over, and everything succeeded.
    Done,
    Started,
    /// Something was wrong. That can be after a swap.
    Refused,
}

/// The abstract machine. Component 0 is the primary slot, and 1 the upgrade slot.
struct Loader<'a> {
    image: &'a Image,
    /// Which component has the image.
    place: usize,
    /// The components that are selected.
    selected: Vec<usize>,
    parameters: [Parameters; 2],
    /// Which components were found to match.
    matches: [bool; 2],
    has_swapped: bool,
}

impl<'a> Loader<'a> {
    fn new(image: &'a Image, place: usize) -> Self {
        Loader {
            image,
            place,
            selected: Vec::new(),
            parameters: [Parameters::default(); 2],
            matches: [false; 2],
            has_swapped: false,
        }
    }

    /// The result is `None` if the command is refused.
    fn step(&mut self, command: &Command) -> Option<End> {
        // All but the first three need exactly one component.
        let only = match self.selected[..] {
            [index] => Some(index),
            _ => None,
        };
        match command {
            Command::SetComponentIndex(index) => self.selected = vec![*index as usize],
            Command::SetAllComponents => self.selected = vec![0, 1],
            Command::OverrideParameters {
                image_digest,
                image_size,
                source_component,
            } => {
                if self.selected.is_empty() {
                    return None;
                }
                for &index in &self.selected {
                    let parameters = &mut self.parameters[index];
                    parameters.digest = image_digest.or(parameters.digest);
                    parameters.size = image_size.or(parameters.size);
                    parameters.source = source_component.or(parameters.source);
                }
            }
            Command::ImageMatch => {
                let index = only?;
                self.matches[index] = false;
                let Parameters { digest, size, .. } = self.parameters[index];
                let body = &self.image.body;
                let is_same = index == self.place
                    && size? as usize == body.len()
                    && digest? == Sha256::digest(body)[..];
                if !is_same {
                    return None;
                }
                self.matches[index] = true;
            }
            Command::Swap => {
                let is_ready = only? == 0
                    && self.parameters[0].source == Some(1)
                    && self.place == 1
                    && self.matches[1];
                if !is_ready {
                    return None;
                }
                self.place = 0;
                self.matches = [false; 2];
                self.has_swapped = true;
            }
            Command::Invoke => {
                let is_ready = only? == 0 && self.matches[0];
                return is_ready.then_some(End::Started);
            }
        }
        Some(End::Done)
    }

    fn run(&mut self, (commands, is_whole): &Commands) -> End {
        for command in commands {
            match self.step(command) {
                Some(End::Done) => {}
                Some(end) => return end,
                None => return End::Refused,
            }
        }
        if *is_whole { End::Done } else { End::Refused }
    }
}

impl Image {
    /// Whether it starts, if it is in the primary slot.
    pub fn starts(&self) -> bool {
        let mut loader = Loader::new(self, 0);
        loader.run(&self.validate) == End::Done && loader.run(&self.invoke) == End::Started
    }

    /// Whether it gets into the primary slot, if it is in the upgrade slot. A mistake
    /// after the swap does not undo that.
    pub fn is_installed(&self) -> bool {
        let mut loader = Loader::new(self, 1);
        loader.run(&self.install);
        loader.has_swapped
    }
}
