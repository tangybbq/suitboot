// SPDX-License-Identifier: Apache-2.0

//! What there is if no image format is selected. It accepts no image, so a
//! bootloader that is built like this never starts anything.

use crate::buffer::Buffer;
use crate::command::{Command, Sequence};
use crate::error::Error;
use crate::flash::Flash;
use crate::front_end::Content;
use crate::image::ImageView;

/// Nothing has to be read in one piece.
pub(crate) const LONGEST_READ: u32 = 0;

/// There is nothing that can be trusted, so this has no values.
#[derive(Clone, Copy, Debug)]
pub enum TrustAnchor {}

/// An image that was accepted, which never happens.
#[derive(Debug)]
pub(crate) struct FrontEnd;

/// The place in a sequence, which is always empty.
#[derive(Debug)]
pub(crate) struct Commands;

impl FrontEnd {
    /// This always fails.
    pub(crate) fn open(
        _devices: &[&mut dyn Flash],
        _image: &ImageView<'_>,
        _anchors: &[TrustAnchor],
        _buffer: &mut Buffer<'_>,
    ) -> Result<Self, Error> {
        Err(Error::NotAuthenticated)
    }

    pub(crate) fn content(&self) -> Content {
        Content {
            offset: 0,
            size: 0,
            start: 0,
        }
    }

    pub(crate) fn size(&self) -> u32 {
        0
    }

    pub(crate) fn commands(&self, _sequence: Sequence) -> Commands {
        Commands
    }

    pub(crate) fn next(
        &self,
        _commands: &mut Commands,
        _devices: &[&mut dyn Flash],
        _image: &ImageView<'_>,
        _matches: bool,
        _buffer: &mut Buffer<'_>,
    ) -> Result<Option<Command>, Error> {
        Ok(None)
    }

    /// This always fails, as no image matches.
    #[cfg_attr(
        not(any(feature = "rollback-comparison", feature = "rollback-counter")),
        expect(dead_code, reason = "only some levels of rollback protection need it")
    )]
    pub(crate) fn counter(
        &self,
        _devices: &[&mut dyn Flash],
        _image: &ImageView<'_>,
        _matches: bool,
    ) -> Result<u64, Error> {
        Err(Error::CommandRefused)
    }
}
