// SPDX-License-Identifier: Apache-2.0

//! The commands that drive the loader.
//!
//! The names and meanings are those of the SUIT manifest. `docs/commands.md`
//! has the design. A front end produces them, and the executor runs them.

use crate::digest::Digest;

/// The component that is the image in the primary slot.
pub(crate) const PRIMARY: u32 = 0;

/// The component that is the image to be installed, wherever its pages are.
pub(crate) const UPGRADE: u32 = 1;

/// How many components there are.
pub(crate) const COMPONENTS: usize = 2;

/// The sequences of commands that the metadata of an image has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sequence {
    /// Put the image in the primary slot.
    Install,
    /// Check the image in the primary slot.
    Validate,
    /// Start it.
    Invoke,
}

/// What to set for a component. Whatever is `None` stays as it was.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Parameters {
    /// The digest of the content of the image.
    pub(crate) image_digest: Option<Digest>,
    /// The size in bytes of that content.
    pub(crate) image_size: Option<u32>,
    /// The component that a swap is with.
    pub(crate) source_component: Option<u32>,
}

impl Parameters {
    /// Replace the values that `new` has.
    pub(crate) fn set(&mut self, new: &Self) {
        if new.image_digest.is_some() {
            self.image_digest = new.image_digest;
        }
        if new.image_size.is_some() {
            self.image_size = new.image_size;
        }
        if new.source_component.is_some() {
            self.source_component = new.source_component;
        }
    }
}

/// One command. Nothing in it has been checked, apart from its signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Command {
    /// Choose the component that the commands after this are for.
    SetComponentIndex(u32),
    /// Choose all of the components.
    #[cfg_attr(
        not(any(test, feature = "front-end-suit")),
        expect(dead_code, reason = "only the front end for SUIT gives this")
    )]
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

/// The commands for an image whose metadata has none.
///
/// These are the ones that a SUIT manifest for the same image would have. The
/// metadata does not say how to install it, so that is always a swap.
#[cfg(any(test, not(feature = "front-end-suit")))]
#[derive(Clone, Debug)]
pub(crate) struct Synthesized {
    sequence: Sequence,
    digest: Digest,
    size: u32,
    /// How many have been given.
    given: u32,
}

#[cfg(any(test, not(feature = "front-end-suit")))]
impl Synthesized {
    /// Start a sequence, for an image with this content.
    pub(crate) fn new(sequence: Sequence, digest: Digest, size: u32) -> Self {
        Synthesized {
            sequence,
            digest,
            size,
            given: 0,
        }
    }

    /// The next command, or `None` at the end of the sequence.
    pub(crate) fn next(&mut self) -> Option<Command> {
        let content = Parameters {
            image_digest: Some(self.digest),
            image_size: Some(self.size),
            source_component: None,
        };
        let command = match (self.sequence, self.given) {
            (Sequence::Install, 0) => Command::SetComponentIndex(PRIMARY),
            (Sequence::Install, 1) => Command::OverrideParameters(Parameters {
                source_component: Some(UPGRADE),
                ..content
            }),
            (Sequence::Install, 2) => Command::SetComponentIndex(UPGRADE),
            (Sequence::Install, 3) => Command::OverrideParameters(content),
            (Sequence::Install, 4) => Command::ImageMatch,
            (Sequence::Install, 5) => Command::SetComponentIndex(PRIMARY),
            (Sequence::Install, 6) => Command::Swap,
            (Sequence::Install, 7) => Command::ImageMatch,
            (Sequence::Validate, 0) => Command::SetComponentIndex(PRIMARY),
            (Sequence::Validate, 1) => Command::OverrideParameters(content),
            (Sequence::Validate, 2) => Command::ImageMatch,
            (Sequence::Invoke, 0) => Command::SetComponentIndex(PRIMARY),
            (Sequence::Invoke, 1) => Command::Invoke,
            _ => return None,
        };
        self.given += 1;
        Some(command)
    }
}
