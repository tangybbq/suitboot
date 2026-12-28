// SPDX-License-Identifier: Apache-2.0

//! A new image has to have a higher security counter than the current one.
//!
//! This prevents mistakes, but not everything that someone who can write to the
//! upgrade slot can do. See `docs/security.md`.

use crate::error::Error;
use crate::flash::Flash;
use crate::front_end::FrontEnd;
use crate::image::ImageView;

pub use super::without_counter::boot;
pub(crate) use super::without_counter::{ImageCounter, Limits};

/// The counter of the image in the primary slot.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OldCounter(u64);

impl OldCounter {
    pub(crate) fn read(
        front_end: &FrontEnd,
        devices: &[&mut dyn Flash],
        matched: Option<ImageView<'_>>,
    ) -> Result<Self, Error> {
        let image = matched.ok_or(Error::CommandRefused)?;
        front_end.counter(devices, &image, true).map(OldCounter)
    }
}

/// What to compare.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Check<'a> {
    /// The front end of the new image, which gives its counter, and that of the old one.
    New(&'a FrontEnd, OldCounter),
    /// There is nothing to compare the image with. It replaces one that cannot be started,
    /// or the swap has already started, or it puts the old image back.
    Nothing,
}

impl<'a> Check<'a> {
    pub(crate) fn for_new(front_end: &'a FrontEnd, _limits: &Limits, old: OldCounter) -> Self {
        Check::New(front_end, old)
    }

    pub(crate) fn for_replace(_front_end: &'a FrontEnd, _limits: &Limits) -> Self {
        Check::Nothing
    }

    pub(crate) fn for_resume(_front_end: &'a FrontEnd, _limits: &Limits) -> Self {
        Check::Nothing
    }

    #[cfg(test)]
    pub(crate) fn nothing() -> Self {
        Check::Nothing
    }

    /// This fails with [`Error::TooOld`] if the counter is not higher.
    pub(crate) fn run(
        &self,
        devices: &[&mut dyn Flash],
        matched: &ImageView<'_>,
    ) -> Result<(), Error> {
        let Check::New(front_end, old) = self else {
            return Ok(());
        };
        if front_end.counter(devices, matched, true)? <= old.0 {
            return Err(Error::TooOld);
        }
        Ok(())
    }
}
