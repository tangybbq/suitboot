// SPDX-License-Identifier: Apache-2.0

//! A reference reader for a small part of SUIT, for use in tests.
//!
//! It is written from the specifications alone, without looking at the decoders
//! that it is compared with. Keep it like that: if they differ, find out which is
//! right from the drafts. It is meant to be simple and clearly correct, not fast: each CBOR
//! item becomes a tree, and the tree is then matched with what is allowed.
//! Anything that is not matched is refused.
//!
//! The codepoints are from draft-ietf-suit-manifest-38, except set-version,
//! which is from draft-ietf-suit-update-management-17, and those of COSE,
//! which are from RFC 9052 and RFC 9864.
//!
//! There is one exception. Reading a sequence up to its first mistake was added when
//! the decoders were known, as that is how the loader does it.
//!
//! It does not calculate the digest or check the signature. `reader.rs` in
//! `suit_image` does that, for whole images.

use minicbor::data::{Int, Tag, Type};
use minicbor::{Decoder, Encoder};
use std::ops::Range;

/// What an envelope and its manifest contain. Positions are in the envelope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Reference {
    /// The SUIT_Digest as it is signed: the contents of its byte string.
    pub(crate) digest: Range<usize>,
    /// The 32 bytes in the SUIT_Digest.
    pub(crate) digest_bytes: Range<usize>,
    /// The contents of the protected header's byte string.
    pub(crate) protected: Range<usize>,
    pub(crate) kid: Range<usize>,
    pub(crate) signature: Range<usize>,
    /// The manifest's byte string with its head, which is what is hashed.
    pub(crate) wrapped: Range<usize>,
    /// The contents of the manifest's byte string.
    pub(crate) manifest: Range<usize>,
    pub(crate) sequence_number: u64,
    pub(crate) components: usize,
    pub(crate) validate: Vec<Command>,
    pub(crate) invoke: Vec<Command>,
    pub(crate) install: Vec<Command>,
}

/// The part of [`Reference`] that does not depend on what the manifest has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Envelope {
    pub(crate) digest: Range<usize>,
    pub(crate) digest_bytes: Range<usize>,
    pub(crate) protected: Range<usize>,
    pub(crate) kid: Range<usize>,
    pub(crate) signature: Range<usize>,
    pub(crate) wrapped: Range<usize>,
    pub(crate) manifest: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Command {
    SetComponentIndex(u32),
    SetAllComponents,
    OverrideParameters {
        image_digest: Option<[u8; 32]>,
        image_size: Option<u32>,
        source_component: Option<u32>,
    },
    ImageMatch,
    Swap,
    Invoke,
}

/// What a manifest contains, apart from what is in its sequences. Positions are in
/// the envelope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Manifest {
    pub(crate) sequence_number: u64,
    pub(crate) components: usize,
    pub(crate) shared: Range<usize>,
    pub(crate) validate: Option<Range<usize>>,
    pub(crate) invoke: Option<Range<usize>>,
    pub(crate) install: Option<Range<usize>>,
}

/// Read an envelope and its manifest. `None` if anything at all is refused.
///
/// This also refuses a mistake in the shared sequence if no other one is there.
pub(crate) fn read(envelope: &[u8]) -> Option<Reference> {
    let outer = read_envelope(envelope)?;
    let manifest = read_manifest(envelope, outer.manifest.clone())?;
    let whole = |own: &Option<Range<usize>>| {
        let (commands, is_whole) = commands(envelope, &manifest, own);
        is_whole.then_some(commands)
    };
    whole(&Some(manifest.shared.clone()))?;
    Some(Reference {
        sequence_number: manifest.sequence_number,
        components: manifest.components,
        validate: whole(&manifest.validate)?,
        invoke: whole(&manifest.invoke)?,
        install: whole(&manifest.install)?,
        digest: outer.digest,
        digest_bytes: outer.digest_bytes,
        protected: outer.protected,
        kid: outer.kid,
        signature: outer.signature,
        wrapped: outer.wrapped,
        manifest: outer.manifest,
    })
}

/// Read the manifest at this place in an envelope. What is in its sequences is not
/// looked at, but an empty string cannot have one.
pub(crate) fn read_manifest(envelope: &[u8], manifest: Range<usize>) -> Option<Manifest> {
    let Value::Map(fields) = item(envelope, manifest)? else {
        return None;
    };

    let mut version = None;
    let mut sequence_number = None;
    let mut common = None;
    let mut validate = None;
    let mut invoke = None;
    let mut install = None;
    // No key is there twice, as `item` has checked that.
    for field in &fields {
        match field {
            (Value::Integer(1), Value::Integer(1)) => version = Some(1),
            (Value::Integer(2), Value::Integer(n)) => {
                sequence_number = Some(u64::try_from(*n).ok()?);
            }
            (Value::Integer(3), Value::Bytes(b)) => common = Some(b),
            (Value::Integer(6), Value::Bytes(b)) => check_version(envelope, b)?,
            (Value::Integer(7), Value::Bytes(b)) if !b.data.is_empty() => validate = Some(b),
            (Value::Integer(9), Value::Bytes(b)) if !b.data.is_empty() => invoke = Some(b),
            // Payload-fetch. What is in it does not matter.
            (Value::Integer(16), Value::Bytes(b)) if !b.data.is_empty() => {}
            (Value::Integer(20), Value::Bytes(b)) if !b.data.is_empty() => install = Some(b),
            _ => return None,
        }
    }
    version?;

    let Value::Map(fields) = item(envelope, common?.contents())? else {
        return None;
    };
    let [
        (Value::Integer(2), Value::Array(components)),
        (Value::Integer(4), Value::Bytes(shared)),
    ] = &fields[..]
    else {
        return None;
    };
    Some(Manifest {
        sequence_number: sequence_number?,
        components: component_count(components)?,
        shared: shared.contents(),
        validate: validate.map(Bytes::contents),
        invoke: invoke.map(Bytes::contents),
        install: install.map(Bytes::contents),
    })
}

/// The commands to run for one of the sequences, which start with the shared one. If
/// there is a mistake, these are those before it, and the result also has `false`.
/// Without the sequence, there are none.
pub(crate) fn commands(
    envelope: &[u8],
    manifest: &Manifest,
    own: &Option<Range<usize>>,
) -> (Vec<Command>, bool) {
    let mut commands = Vec::new();
    let Some(own) = own else {
        return (commands, true);
    };
    if manifest.components == 1 {
        commands.push(Command::SetComponentIndex(0));
    }
    let is_whole = [&manifest.shared, own]
        .into_iter()
        .all(|part| sequence(envelope, part, manifest.components, &mut commands).is_some());
    (commands, is_whole)
}

/// Read the envelope alone. The manifest has to be a byte string, but what is
/// in it is not looked at.
pub(crate) fn read_envelope(envelope: &[u8]) -> Option<Envelope> {
    let Value::Tag(107, inner) = item(envelope, 0..envelope.len())? else {
        return None;
    };
    let Value::Map(fields) = *inner else {
        return None;
    };
    let [
        (Value::Integer(2), Value::Bytes(wrapper)),
        (Value::Integer(3), Value::Bytes(manifest)),
    ] = &fields[..]
    else {
        return None;
    };

    let Value::Array(wrapper) = item(envelope, wrapper.contents())? else {
        return None;
    };
    let [Value::Bytes(digest), Value::Bytes(sign1)] = &wrapper[..] else {
        return None;
    };
    let digest_bytes = sha256_digest(envelope, digest)?;

    // COSE_Sign1
    let Value::Tag(18, sign1) = item(envelope, sign1.contents())? else {
        return None;
    };
    let Value::Array(sign1) = *sign1 else {
        return None;
    };
    let [
        Value::Bytes(protected),
        Value::Map(unprotected),
        Value::Null,
        Value::Bytes(signature),
    ] = &sign1[..]
    else {
        return None;
    };
    let Value::Map(header) = item(envelope, protected.contents())? else {
        return None;
    };
    let [(Value::Integer(1), Value::Integer(-9))] = &header[..] else {
        return None;
    };
    let [(Value::Integer(4), Value::Bytes(kid))] = &unprotected[..] else {
        return None;
    };
    if kid.data.len() != 32 || signature.data.len() != 64 {
        return None;
    }

    Some(Envelope {
        digest: digest.contents(),
        digest_bytes: digest_bytes.contents(),
        protected: protected.contents(),
        kid: kid.contents(),
        signature: signature.contents(),
        wrapped: manifest.with_head(),
        manifest: manifest.contents(),
    })
}

/// Read a SUIT_Digest from the contents of `bytes`, and return the hash in it.
fn sha256_digest<'a>(envelope: &'a [u8], bytes: &Bytes) -> Option<Bytes<'a>> {
    let Value::Array(digest) = item(envelope, bytes.contents())? else {
        return None;
    };
    match &digest[..] {
        [Value::Integer(-16), Value::Bytes(hash)] if hash.data.len() == 32 => Some(hash.clone()),
        _ => None,
    }
}

/// Check that a version is an array of at least one integer.
fn check_version(envelope: &[u8], bytes: &Bytes) -> Option<()> {
    let Value::Array(parts) = item(envelope, bytes.contents())? else {
        return None;
    };
    let integers = parts.iter().all(|part| matches!(part, Value::Integer(_)));
    (integers && !parts.is_empty()).then_some(())
}

/// The number of components, if they are the ones that are allowed.
fn component_count(components: &[Value]) -> Option<usize> {
    let allowed: [[&[u8]; 2]; 2] = [[&[0], &[0]], [&[0], &[1]]];
    if components.is_empty() || components.len() > allowed.len() {
        return None;
    }
    for (component, allowed) in components.iter().zip(allowed) {
        let Value::Array(parts) = component else {
            return None;
        };
        let [Value::Bytes(first), Value::Bytes(second)] = &parts[..] else {
            return None;
        };
        if [first.data, second.data] != allowed {
            return None;
        }
    }
    Some(components.len())
}

/// Read the commands that one sequence has itself, one after the other, up to the
/// first mistake. That gives `None`. Whatever follows the last command is a mistake in
/// that one.
fn sequence(
    envelope: &[u8],
    range: &Range<usize>,
    components: usize,
    commands: &mut Vec<Command>,
) -> Option<()> {
    let input = envelope.get(range.clone())?;
    let mut decoder = Decoder::new(input);
    let count = decoder.array().ok()??;
    let mut head = Encoder::new(Vec::new());
    head.array(count).ok()?;
    if head.into_writer() != input[..decoder.position()] {
        return None;
    }
    // This is a limit of the loader. The drafts have none.
    let count = u32::try_from(count).ok()?;
    // Each command is a code and an argument.
    if count == 0 || !count.is_multiple_of(2) {
        return None;
    }
    let mut left = count / 2;
    let mut is_first = true;
    while left > 0 {
        let pair = [(); 2].map(|()| next_item(&mut decoder, range.start));
        let [Some(code), Some(argument)] = pair else {
            return None;
        };
        // With more than one component, set-component-index has to be first.
        if is_first && components > 1 && !matches!(code, Value::Integer(12)) {
            return None;
        }
        let command = command(envelope, &[code, argument], components)?;
        is_first = false;
        left -= 1;
        if left == 0 && decoder.position() != input.len() {
            return None;
        }
        commands.push(command);
    }
    Some(())
}

fn command(envelope: &[u8], pair: &[Value; 2], components: usize) -> Option<Command> {
    match pair {
        [Value::Integer(12), Value::Integer(index)] => {
            let index = u32::try_from(*index).ok()?;
            let known = usize::try_from(index).ok()? < components;
            known.then_some(Command::SetComponentIndex(index))
        }
        // "All" means all of those in the manifest, which may be only one.
        [Value::Integer(12), Value::Bool(true)] if components == 1 => {
            Some(Command::SetComponentIndex(0))
        }
        [Value::Integer(12), Value::Bool(true)] => Some(Command::SetAllComponents),
        [Value::Integer(20), Value::Map(parameters)] => {
            override_parameters(envelope, parameters, components)
        }
        // These have a reporting policy, which is four bits.
        [Value::Integer(3), Value::Integer(0..=15)] => Some(Command::ImageMatch),
        [Value::Integer(31), Value::Integer(0..=15)] => Some(Command::Swap),
        [Value::Integer(23), Value::Integer(0..=15)] => Some(Command::Invoke),
        _ => None,
    }
}

fn override_parameters(
    envelope: &[u8],
    parameters: &[(Value, Value)],
    components: usize,
) -> Option<Command> {
    if parameters.is_empty() {
        return None;
    }
    let mut image_digest = None;
    let mut image_size = None;
    let mut source_component = None;
    for parameter in parameters {
        match parameter {
            (Value::Integer(3), Value::Bytes(digest)) => {
                let hash = sha256_digest(envelope, digest)?;
                image_digest = Some(hash.data.try_into().ok()?);
            }
            (Value::Integer(14), Value::Integer(n)) => {
                image_size = Some(u32::try_from(*n).ok()?);
            }
            (Value::Integer(22), Value::Integer(n)) => {
                let source = u32::try_from(*n).ok()?;
                if usize::try_from(source).ok()? >= components {
                    return None;
                }
                source_component = Some(source);
            }
            _ => return None,
        }
    }
    Some(Command::OverrideParameters {
        image_digest,
        image_size,
        source_component,
    })
}

// The rest is about CBOR alone.

/// A CBOR item. The kinds that are not here, such as text and floating point,
/// have no use in this file, and are refused.
#[derive(Debug)]
enum Value<'a> {
    /// Major types 0 and 1. All of their values fit in an `i128`.
    Integer(i128),
    Bytes(Bytes<'a>),
    Array(Vec<Value<'a>>),
    Map(Vec<(Value<'a>, Value<'a>)>),
    Tag(u64, Box<Value<'a>>),
    Bool(bool),
    Null,
}

/// A byte string, and where it is in the envelope.
#[derive(Clone, Debug)]
struct Bytes<'a> {
    data: &'a [u8],
    /// Where the head is.
    head: usize,
    /// Where the contents end.
    end: usize,
}

impl Bytes<'_> {
    fn contents(&self) -> Range<usize> {
        self.end - self.data.len()..self.end
    }

    fn with_head(&self) -> Range<usize> {
        self.head..self.end
    }
}

/// How many levels of arrays, maps and tags one item may have. Nothing that is
/// accepted has more than four. The limit is there to keep the stack small.
const MAX_DEPTH: usize = 8;

/// Read the one item that fills `range`, which has to have the deterministic
/// encoding of RFC 8949, section 4.2.1.
///
/// That encoding has the shortest heads and only definite lengths, so there is
/// only one way to write a value. It is therefore enough to encode the value
/// again and compare. The order of the keys in a map is not found like this, and
/// `decode` checks it.
fn item(envelope: &[u8], range: Range<usize>) -> Option<Value<'_>> {
    let input = envelope.get(range.clone())?;
    let mut decoder = Decoder::new(input);
    let value = next_item(&mut decoder, range.start)?;
    (decoder.position() == input.len()).then_some(value)
}

/// The same for the next item, which something can come after.
fn next_item<'a>(decoder: &mut Decoder<'a>, start: usize) -> Option<Value<'a>> {
    let from = decoder.position();
    let value = decode(decoder, start, MAX_DEPTH)?;
    let mut encoder = Encoder::new(Vec::new());
    encode(&mut encoder, &value)?;
    (encoder.into_writer() == decoder.input()[from..decoder.position()]).then_some(value)
}

/// Decode the next item. `start` is where the decoder's input is in the
/// envelope.
fn decode<'a>(decoder: &mut Decoder<'a>, start: usize, depth: usize) -> Option<Value<'a>> {
    let depth = depth.checked_sub(1)?;
    let head = decoder.position();
    Some(match decoder.datatype().ok()? {
        Type::U8
        | Type::U16
        | Type::U32
        | Type::U64
        | Type::I8
        | Type::I16
        | Type::I32
        | Type::I64
        | Type::Int => Value::Integer(decoder.int().ok()?.into()),
        Type::Bytes => Value::Bytes(Bytes {
            data: decoder.bytes().ok()?,
            head: start + head,
            end: start + decoder.position(),
        }),
        // The lengths of arrays and maps are only what the input claims, so
        // nothing is allocated for them in advance. Each item takes at least
        // one byte, so the loops end when the input does.
        Type::Array => {
            let mut items = Vec::new();
            for _ in 0..decoder.array().ok()?? {
                items.push(decode(decoder, start, depth)?);
            }
            Value::Array(items)
        }
        Type::Map => {
            let mut entries = Vec::new();
            let mut previous: &[u8] = &[];
            for _ in 0..decoder.map().ok()?? {
                let from = decoder.position();
                let key = decode(decoder, start, depth)?;
                // The order is that of the encoded keys, byte by byte.
                let encoded = &decoder.input()[from..decoder.position()];
                if encoded <= previous {
                    return None;
                }
                previous = encoded;
                entries.push((key, decode(decoder, start, depth)?));
            }
            Value::Map(entries)
        }
        Type::Tag => {
            let tag = decoder.tag().ok()?.as_u64();
            Value::Tag(tag, Box::new(decode(decoder, start, depth)?))
        }
        Type::Bool => Value::Bool(decoder.bool().ok()?),
        Type::Null => {
            decoder.null().ok()?;
            Value::Null
        }
        _ => return None,
    })
}

/// Write the deterministic encoding of a value.
fn encode(encoder: &mut Encoder<Vec<u8>>, value: &Value) -> Option<()> {
    match value {
        Value::Integer(n) => encoder.int(Int::try_from(*n).ok()?).ok()?,
        Value::Bytes(bytes) => encoder.bytes(bytes.data).ok()?,
        Value::Array(items) => {
            encoder.array(items.len() as u64).ok()?;
            for item in items {
                encode(encoder, item)?;
            }
            encoder
        }
        Value::Map(entries) => {
            encoder.map(entries.len() as u64).ok()?;
            for (key, value) in entries {
                encode(encoder, key)?;
                encode(encoder, value)?;
            }
            encoder
        }
        Value::Tag(tag, inner) => {
            encoder.tag(Tag::new(*tag)).ok()?;
            encode(encoder, inner)?;
            encoder
        }
        Value::Bool(b) => encoder.bool(*b).ok()?,
        Value::Null => encoder.null().ok()?,
    };
    Some(())
}
