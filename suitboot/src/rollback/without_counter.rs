// SPDX-License-Identifier: Apache-2.0

//! What the levels without a counter in the device have in common.

use crate::boot::{Start, Trusted, run_boot};
use crate::buffer::Buffer;
use crate::error::Error;
use crate::flash::Flash;
use crate::front_end::{FrontEnd, TrustAnchor};
use crate::image::ImageView;
use crate::layout::Layout;

/// The device allows any image that is authenticated.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits;

/// Nothing has to be known of the image that is started.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ImageCounter;

impl Limits {
    /// For tests, which is the same as always here.
    #[cfg(all(test, feature = "front-end-test"))]
    pub(crate) const ANY: Self = Limits;

    pub(crate) fn check_start(
        &self,
        _front_end: &FrontEnd,
        _devices: &[&mut dyn Flash],
        _matched: Option<ImageView<'_>>,
    ) -> Result<ImageCounter, Error> {
        Ok(ImageCounter)
    }
}

/// Install, resume, finish or revert an upgrade, as the marks and the table in
/// the upgrade slot say, and then find where to start the image in the primary
/// slot. `docs/swap.md` describes the first decision, and `docs/security.md`
/// what is done if an image is not accepted.
///
/// The image to start is always authenticated by one of the `anchors`, after
/// the last write. The caller must not start anything else.
///
/// Before any page of an image changes, the one that the primary slot will end up
/// with is authenticated. The table is then made from the pages of both images,
/// or if it was there already, they are compared with it. If anything is wrong,
/// neither image changes, and the one in the primary slot is started if it can
/// be.
///
/// An image that is being tested is reverted by the next call, unless
/// [`confirm`](crate::application::confirm) comes first.
///
/// This fails if there is nothing to start. That is normally
/// [`Error::NotAuthenticated`]. The next call tries again.
pub fn boot(
    devices: &mut [&mut dyn Flash],
    layout: &Layout,
    anchors: &[TrustAnchor],
    buffer: &mut Buffer<'_>,
) -> Result<Start, Error> {
    let trusted = Trusted {
        anchors,
        limits: Limits,
    };
    run_boot(devices, layout, &trusted, buffer).map(|(start, _)| start)
}
