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

unsafe extern "C" {
    safe fn sim_check_without_numbers() -> c::sb_error;
}

/// Have C check whether a new swap can be done, without what it has to compare.
pub fn check_without_numbers() -> Result<(), Error> {
    result_from_c(sim_check_without_numbers())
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
        counter_error: None,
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

#[cfg(any(
    feature = "front-end-test",
    feature = "front-end-mcuboot",
    feature = "front-end-suit"
))]
mod opened;

#[cfg(any(
    feature = "front-end-test",
    feature = "front-end-mcuboot",
    feature = "front-end-suit"
))]
pub use opened::*;

#[cfg(all(
    any(feature = "front-end-mcuboot", feature = "front-end-suit"),
    not(feature = "front-end-test")
))]
mod signed;

#[cfg(all(
    any(feature = "front-end-mcuboot", feature = "front-end-suit"),
    not(feature = "front-end-test")
))]
pub use signed::*;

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
    #[cfg(any(
        feature = "front-end-test",
        feature = "front-end-mcuboot",
        feature = "front-end-suit"
    ))]
    add_type!(opened::RawFrontEnd, metadata, content, size);
}
