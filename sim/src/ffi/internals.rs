// SPDX-License-Identifier: Apache-2.0

//! What is private to the C library, for the tests that are unit tests in Rust.
//!
//! The commands and the content of an image are private in the Rust as well, so
//! there are types for them here.

mod suit;

use std::cell::Cell;

use suitboot::digest::Digest;
use suitboot::flash::{Error, Flash};

use super::{CCode, c, result_from_c};
use crate::config::Slots;
use crate::trust::Start;

pub use suit::{Suit, SuitEnvelope, SuitRange, read_suit};

/// The component that is the image in the primary slot.
pub const PRIMARY: u32 = 0;

/// The component that is the image to be installed.
pub const UPGRADE: u32 = 1;

/// The sequences of commands that the metadata of an image has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sequence {
    /// Put the image in the primary slot.
    Install,
    /// Check the image in the primary slot.
    Validate,
    /// Start it.
    Invoke,
}

impl Sequence {
    fn to_c(self) -> u32 {
        match self {
            Sequence::Install => 0,
            Sequence::Validate => 1,
            Sequence::Invoke => 2,
        }
    }
}

/// What to set for a component. Whatever is `None` stays as it was.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Parameters {
    /// The digest of the content of the image.
    pub image_digest: Option<Digest>,
    /// The size in bytes of that content.
    pub image_size: Option<u32>,
    /// The component that a swap is with.
    pub source_component: Option<u32>,
}

/// One command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Choose the component that the commands after this are for.
    SetComponentIndex(u32),
    /// Choose all of the components.
    SetAllComponents,
    /// Set parameters of the current component, or of all of them.
    OverrideParameters(Parameters),
    /// Check the content of the current component against its parameters.
    ImageMatch,
    /// Exchange the current component with its source component.
    Swap,
    /// Start the current component. This ends the run.
    Invoke,
}

/// Where the parts of an image are. This has the same layout in C.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Content {
    /// Where the part that the digest covers starts.
    pub offset: u32,
    /// The size of that part.
    pub size: u32,
    /// Where to start the image.
    pub start: u32,
}

const HAS_DIGEST: u32 = 1;
const HAS_SIZE: u32 = 2;
const HAS_SOURCE: u32 = 4;

/// How many commands C has room for.
const MOST_COMMANDS: usize = 16;

/// `struct sim_command`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RawCommand {
    kind: u32,
    component_index: u32,
    parameters: u32,
    image_size: u32,
    source_component: u32,
    image_digest: [u8; 32],
}

/// `struct sim_run`.
#[repr(C)]
#[derive(Default)]
struct RawRun {
    ready: bool,
    started: bool,
    has_swapped: bool,
    matches: bool,
    start: c::sb_start,
}

impl Command {
    fn to_c(self) -> RawCommand {
        let mut raw = RawCommand::default();
        raw.kind = match self {
            Command::SetComponentIndex(index) => {
                raw.component_index = index;
                0
            }
            Command::SetAllComponents => 1,
            Command::OverrideParameters(parameters) => {
                if let Some(Digest::Sha256(digest)) = parameters.image_digest {
                    raw.parameters |= HAS_DIGEST;
                    raw.image_digest = digest;
                }
                if let Some(size) = parameters.image_size {
                    raw.parameters |= HAS_SIZE;
                    raw.image_size = size;
                }
                if let Some(source) = parameters.source_component {
                    raw.parameters |= HAS_SOURCE;
                    raw.source_component = source;
                }
                2
            }
            Command::ImageMatch => 3,
            Command::Swap => 4,
            Command::Invoke => 5,
        };
        raw
    }

    fn from_c(raw: &RawCommand) -> Self {
        let has = |parameter| raw.parameters & parameter != 0;
        match raw.kind {
            0 => Command::SetComponentIndex(raw.component_index),
            1 => Command::SetAllComponents,
            2 => Command::OverrideParameters(Parameters {
                image_digest: has(HAS_DIGEST).then_some(Digest::Sha256(raw.image_digest)),
                image_size: has(HAS_SIZE).then_some(raw.image_size),
                source_component: has(HAS_SOURCE).then_some(raw.source_component),
            }),
            3 => Command::ImageMatch,
            4 => Command::Swap,
            5 => Command::Invoke,
            kind => panic!("C gave a command of kind {kind}"),
        }
    }
}

unsafe extern "C" {
    fn sim_run_commands(
        devices: *mut c::sb_flash,
        layout: *const c::sb_layout,
        buffer: *mut c::sb_buffer,
        is_install: bool,
        content: *const Content,
        commands: *const RawCommand,
        count: usize,
        result: *mut RawRun,
    ) -> c::sb_error;
    fn sim_synthesize(
        sequence: u32,
        digest: *const u8,
        size: u32,
        commands: *mut RawCommand,
    ) -> usize;
}

/// What some commands did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    /// Where to start the image, if there was a command to do that.
    pub result: Result<Option<Start>, Error>,
    /// Whether the image was installed.
    pub has_swapped: bool,
    /// Whether the image of the current component is known to match after it.
    pub matches: bool,
}

/// Run commands in C, up to the first that fails or that starts the image. They
/// are for the image in the primary slot, or to install the one that was
/// requested.
///
/// # Panics
///
/// If there is no request to go by.
pub fn run_commands(
    devices: &mut [&mut dyn Flash],
    slots: &Slots,
    buffer: &mut [u8],
    is_install: bool,
    content: Content,
    commands: &[Command],
) -> Run {
    let commands: Vec<_> = commands.iter().map(|command| command.to_c()).collect();
    let mut run = RawRun::default();
    // SAFETY: the devices are those of the layout, which is initialized, as is
    // the buffer. The other pointers are to values with the right types, and the
    // commands have their own length.
    let value = CCode::with_buffer(devices, slots, buffer, |array, layout, buffer| unsafe {
        sim_run_commands(
            array,
            layout,
            buffer,
            is_install,
            &content,
            commands.as_ptr(),
            commands.len(),
            &mut run,
        )
    });
    let result = result_from_c(value.expect("the layout should be valid"));
    assert!(run.ready, "there should be a request: {result:?}");
    assert!(result.is_ok() || !run.started, "it failed, and started");
    let start = Start {
        device: run.start.device,
        offset: run.start.offset,
    };
    Run {
        result: result.map(|()| run.started.then_some(start)),
        has_swapped: run.has_swapped,
        matches: run.matches,
    }
}

/// The commands that C gives for a sequence, for an image that has none.
pub fn synthesize(sequence: Sequence, digest: Digest, size: u32) -> Vec<Command> {
    let Digest::Sha256(digest) = digest;
    let mut commands = [RawCommand::default(); MOST_COMMANDS];
    // SAFETY: the digest has the right size, and there is room for as many
    // commands as C can give.
    let count = unsafe {
        sim_synthesize(
            sequence.to_c(),
            digest.as_ptr(),
            size,
            commands.as_mut_ptr(),
        )
    };
    commands[..count].iter().map(Command::from_c).collect()
}

/// What is told of each call to the front end for the next command: all of the
/// image that it was given, and whether that is known to match.
pub type Watcher = fn(contents: &[u8], matches: bool);

thread_local! {
    static WATCHER: Cell<Option<Watcher>> = const { Cell::new(None) };
}

/// Run `call`, and tell `watcher` what the bootloader in C gives its front end
/// for each command. The image is read for this first, which the flash sees.
/// The watcher must not panic.
pub fn watch_next<R>(watcher: Watcher, call: impl FnOnce() -> R) -> R {
    WATCHER.set(Some(watcher));
    let result = call();
    WATCHER.set(None);
    result
}

// What `sim_front_end_next()` calls.

#[unsafe(no_mangle)]
extern "C" fn sim_is_watched() -> bool {
    WATCHER.get().is_some()
}

#[unsafe(no_mangle)]
unsafe extern "C" fn sim_watch(contents: *const u8, len: usize, matches: bool) {
    if let Some(watcher) = WATCHER.get() {
        // SAFETY: C passes a pointer that is valid for the length.
        watcher(
            unsafe { std::slice::from_raw_parts(contents, len) },
            matches,
        );
    }
}

#[cfg(all(feature = "front-end-mcuboot", not(feature = "front-end-test")))]
pub use mcuboot::*;

/// What only the image format of MCUboot has.
#[cfg(all(feature = "front-end-mcuboot", not(feature = "front-end-test")))]
mod mcuboot {
    use super::*;
    use crate::ffi::psa;

    /// `struct sb_front_end`.
    #[repr(C)]
    #[derive(Default)]
    pub(super) struct RawFrontEnd {
        pub(super) digest: c::sb_digest,
        pub(super) content: Content,
        pub(super) size: u32,
    }

    unsafe extern "C" {
        fn sim_open(
            devices: *mut c::sb_flash,
            layout: *const c::sb_layout,
            buffer: *mut c::sb_buffer,
            anchors: *const c::sb_trust_anchor,
            count: usize,
            front_end: *mut RawFrontEnd,
        ) -> c::sb_error;
        fn sim_commands(
            front_end: *const RawFrontEnd,
            devices: *const c::sb_flash,
            buffer: *const c::sb_buffer,
            sequence: u32,
            commands: *mut RawCommand,
        ) -> usize;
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
        /// Have C read the key in this SPKI structure. It is `None` if C says that
        /// it is not valid.
        pub fn from_spki(der: &[u8]) -> Result<Option<Self>, Error> {
            // What was there before must not matter.
            let mut anchor = c::sb_trust_anchor {
                key: c::sb_public_key {
                    algorithm: 1,
                    ecdsa_p256: [4; 65],
                },
                hash: c::sb_digest {
                    function: 1,
                    sha256: [0; 32],
                },
            };
            let mut valid = true;
            psa::start_call();
            // SAFETY: the pointer is valid for the length, and the others are to
            // somewhere for the results.
            let result = result_from_c(unsafe {
                c::sb_trust_anchor_from_spki(&mut anchor, der.as_ptr(), der.len(), &mut valid)
            });
            psa::check_call();
            if result.is_err() || !valid {
                assert!(!valid, "it failed, but is valid");
                let is_empty = anchor.key.algorithm == 0 && anchor.hash.function == 0;
                assert!(is_empty, "there is something to trust");
            }
            result.map(|()| valid.then_some(AnchorInC { anchor }))
        }

        /// What an image has to have to select it.
        pub fn hash(&self) -> Digest {
            assert_eq!(self.anchor.hash.function, 1);
            Digest::Sha256(self.anchor.hash.sha256)
        }

        /// Whether the key made this signature, which is in DER, or raw.
        pub fn verifies(
            &self,
            digest: &Digest,
            signature: &[u8],
            is_raw: bool,
        ) -> Result<bool, Error> {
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
            // SAFETY: it is initialized, and not used again.
            unsafe { c::sb_trust_anchor_deinit(&mut self.anchor) };
        }
    }

    /// An image that the front end in C accepted.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Opened {
        /// Where the parts of it are.
        pub content: Content,
        /// The digest that was signed.
        pub digest: Digest,
        sequences: [Vec<Command>; 3],
    }

    impl Opened {
        /// The commands of a sequence.
        pub fn sequence(&self, sequence: Sequence) -> Vec<Command> {
            self.sequences[sequence.to_c() as usize].clone()
        }
    }

    /// Have the front end in C open the image in the primary slot. This does not
    /// compare it with its digest.
    pub fn open(
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        anchors: &[&AnchorInC],
        buffer: &mut [u8],
    ) -> Result<Opened, Error> {
        let anchors: Vec<_> = anchors.iter().map(|anchor| anchor.anchor).collect();
        let mut front_end = RawFrontEnd::default();
        let mut sequences = [const { Vec::new() }; 3];
        CCode::with_buffer(devices, slots, buffer, |array, layout, buffer| {
            // SAFETY: the devices are those of the layout, which is initialized,
            // as are the buffer and the anchors.
            result_from_c(unsafe {
                sim_open(
                    array,
                    layout,
                    buffer,
                    anchors.as_ptr(),
                    anchors.len(),
                    &mut front_end,
                )
            })?;
            for sequence in [Sequence::Install, Sequence::Validate, Sequence::Invoke] {
                let mut commands = [RawCommand::default(); MOST_COMMANDS];
                let number = sequence.to_c();
                // SAFETY: the front end was opened, and there is room for as many
                // commands as C can give.
                let count = unsafe {
                    sim_commands(&front_end, array, buffer, number, commands.as_mut_ptr())
                };
                let commands = commands[..count].iter().map(Command::from_c);
                sequences[number as usize] = commands.collect();
            }
            Ok(())
        })??;
        Ok(Opened {
            content: front_end.content,
            digest: Digest::Sha256(front_end.digest.sha256),
            sequences,
        })
    }

    /// Have C convert a signature from DER to r and s. The result is `None` if it
    /// refuses it.
    pub fn signature_from_der(der: &[u8]) -> Option<[u8; 64]> {
        // This is a separate allocation of just the right size, so that a
        // sanitizer sees a read that is outside of it.
        let der = der.to_vec().into_boxed_slice();
        let mut raw = [0; 64];
        // SAFETY: both pointers are valid for the lengths that C uses.
        unsafe { sb_p256_signature_from_der(raw.as_mut_ptr(), der.as_ptr(), der.len()) }
            .then_some(raw)
    }
}

/// Add the numbers for the test that compares this with the headers, in the
/// order of `c/check.c`.
#[cfg(test)]
pub(super) fn add_types(list: &mut Vec<(String, usize)>) {
    use std::mem::{align_of, offset_of, size_of};

    macro_rules! add_type {
        ($type:ty $(, $field:ident)*) => {
            let name = stringify!($type);
            list.push((format!("size of {name}"), size_of::<$type>()));
            list.push((format!("alignment of {name}"), align_of::<$type>()));
            $(
                let name = concat!(stringify!($type), ".", stringify!($field));
                list.push((format!("offset of {name}"), offset_of!($type, $field)));
                // SAFETY: the pointer is only used for its type.
                let size = super::tests::field_size(|value: *const $type| unsafe {
                    &raw const (*value).$field
                });
                list.push((format!("size of {name}"), size));
            )*
        };
    }
    for command in [
        Command::SetComponentIndex(0),
        Command::SetAllComponents,
        Command::OverrideParameters(Parameters::default()),
        Command::ImageMatch,
        Command::Swap,
        Command::Invoke,
    ] {
        list.push((format!("{command:?}"), command.to_c().kind as usize));
    }
    for sequence in [Sequence::Install, Sequence::Validate, Sequence::Invoke] {
        list.push((format!("{sequence:?}"), sequence.to_c() as usize));
    }
    list.push(("PRIMARY".into(), PRIMARY as usize));
    list.push(("UPGRADE".into(), UPGRADE as usize));
    list.push(("MOST_COMMANDS".into(), MOST_COMMANDS));
    add_type!(Content, offset, size, start);
    add_type!(
        RawCommand,
        kind,
        component_index,
        parameters,
        image_size,
        source_component,
        image_digest
    );
    add_type!(RawRun, ready, started, has_swapped, matches, start);
    add_type!(SuitRange, offset, len);
    add_type!(
        SuitEnvelope,
        digest,
        digest_bytes,
        protected_header,
        key_id,
        signature,
        hashed,
        manifest
    );
    add_type!(
        suit::RawSuit,
        has_envelope,
        envelope,
        has_manifest,
        sequence_number,
        components,
        counts
    );
    #[cfg(all(feature = "front-end-mcuboot", not(feature = "front-end-test")))]
    {
        add_type!(mcuboot::RawFrontEnd, digest, content, size);
    }
}
