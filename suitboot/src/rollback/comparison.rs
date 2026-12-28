// SPDX-License-Identifier: Apache-2.0

//! A new image has to have a higher security counter than the current one.
//!
//! This prevents mistakes, but not everything that someone who can write to the
//! upgrade slot can do. See `docs/security.md`.

use crate::error::Error;
use crate::flash::Flash;
use crate::front_end::FrontEnd;
use crate::image::ImageView;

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
pub(crate) struct Check<'a> {
    /// The front end of the new image, which gives its counter.
    front_end: &'a FrontEnd,
    old: OldCounter,
}

impl<'a> Check<'a> {
    pub(crate) fn new(front_end: &'a FrontEnd, old: OldCounter) -> Self {
        Check { front_end, old }
    }

    /// This fails with [`Error::TooOld`] if the counter is not higher.
    pub(crate) fn run(
        &self,
        devices: &[&mut dyn Flash],
        matched: &ImageView<'_>,
    ) -> Result<(), Error> {
        if self.front_end.counter(devices, matched, true)? <= self.old.0 {
            return Err(Error::TooOld);
        }
        Ok(())
    }
}
