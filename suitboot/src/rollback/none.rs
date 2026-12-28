// SPDX-License-Identifier: Apache-2.0

//! No rollback protection. Any image that is authenticated can be installed, and no
//! counter is read.

use core::marker::PhantomData;

use crate::error::Error;
use crate::flash::Flash;
use crate::front_end::FrontEnd;
use crate::image::ImageView;

/// Nothing has to be known.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OldCounter;

impl OldCounter {
    pub(crate) fn read(
        _front_end: &FrontEnd,
        _devices: &[&mut dyn Flash],
        _matched: Option<ImageView<'_>>,
    ) -> Result<Self, Error> {
        Ok(OldCounter)
    }
}

/// Nothing is checked.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Check<'a>(PhantomData<&'a FrontEnd>);

impl<'a> Check<'a> {
    pub(crate) fn new(_front_end: &'a FrontEnd, _old: OldCounter) -> Self {
        Check(PhantomData)
    }

    pub(crate) fn run(
        &self,
        _devices: &[&mut dyn Flash],
        _matched: &ImageView<'_>,
    ) -> Result<(), Error> {
        Ok(())
    }
}
