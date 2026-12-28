// SPDX-License-Identifier: Apache-2.0

//! No image can have a lower security counter than the device, which keeps one in storage
//! that the application cannot lower.
//!
//! It does not matter what the marks claim, so this also stops someone who can write to
//! the upgrade slot. See `docs/security.md`.

use crate::boot::{Start, Trusted, read_counter_again, run_boot};
use crate::buffer::Buffer;
use crate::counter::SecurityCounter;
use crate::error::Error;
use crate::flash::Flash;
use crate::front_end::{FrontEnd, TrustAnchor};
use crate::image::ImageView;
use crate::layout::Layout;

/// What the counter of the device allows, as it was when this boot started.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    /// The value of the counter. An image with a lower one is too old.
    lowest: u64,
    /// The largest value that the counter can store.
    highest: u64,
}

/// The counter of an image.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ImageCounter(u64);

impl Limits {
    /// For tests: every image is allowed.
    #[cfg(all(test, feature = "front-end-test"))]
    pub(crate) const ANY: Self = Limits {
        lowest: 0,
        highest: u64::MAX,
    };

    /// Read the counter of an image that matches. This fails with [`Error::TooOld`] if it
    /// is too low.
    fn read(
        &self,
        front_end: &FrontEnd,
        devices: &[&mut dyn Flash],
        matched: &ImageView<'_>,
    ) -> Result<ImageCounter, Error> {
        let counter = front_end.counter(devices, matched, true)?;
        if counter < self.lowest {
            return Err(Error::TooOld);
        }
        Ok(ImageCounter(counter))
    }

    pub(crate) fn check_start(
        &self,
        front_end: &FrontEnd,
        devices: &[&mut dyn Flash],
        matched: Option<ImageView<'_>>,
    ) -> Result<ImageCounter, Error> {
        self.read(front_end, devices, &matched.ok_or(Error::CommandRefused)?)
    }
}

/// Nothing else has to be known, as the images are not compared with each other.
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

/// What to check an image with.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Check<'a> {
    /// It is new, so the counter also has to be able to catch up with it.
    New(&'a FrontEnd, Limits),
    /// The swap has already started, or puts the old image back.
    Resume(&'a FrontEnd, Limits),
    /// There is no front end in some tests.
    #[cfg(test)]
    Nothing,
}

impl<'a> Check<'a> {
    pub(crate) fn for_new(front_end: &'a FrontEnd, limits: &Limits, _old: OldCounter) -> Self {
        Check::New(front_end, *limits)
    }

    pub(crate) fn for_replace(front_end: &'a FrontEnd, limits: &Limits) -> Self {
        Check::New(front_end, *limits)
    }

    pub(crate) fn for_resume(front_end: &'a FrontEnd, limits: &Limits) -> Self {
        Check::Resume(front_end, *limits)
    }

    #[cfg(test)]
    pub(crate) fn nothing() -> Self {
        Check::Nothing
    }

    /// This fails with [`Error::TooOld`] if the counter is lower than that of the device.
    pub(crate) fn run(
        &self,
        devices: &[&mut dyn Flash],
        matched: &ImageView<'_>,
    ) -> Result<(), Error> {
        match self {
            Check::New(front_end, limits) => {
                let ImageCounter(counter) = limits.read(front_end, devices, matched)?;
                if counter > limits.highest {
                    return Err(Error::CommandRefused);
                }
            }
            Check::Resume(front_end, limits) => {
                limits.read(front_end, devices, matched)?;
            }
            #[cfg(test)]
            Check::Nothing => (),
        }
        Ok(())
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
/// No image is started, or put in the primary slot, if its security counter is lower than
/// `counter` was when this was called. A new image is not installed either if its counter
/// is above [`highest`](SecurityCounter::highest). If the counter cannot be read, this
/// fails with the same error, and changes nothing.
///
/// Once no upgrade is under way, this raises the counter to that of the image that it
/// gives. Nothing can go back to an older one after that, so the image is authenticated
/// once more first, and has to have the same counter. If any of that fails, the image can be
/// started all the same, and [`Start::counter_error`] has the error. The next call tries
/// again.
///
/// This fails if there is nothing to start. That is normally
/// [`Error::NotAuthenticated`], or [`Error::TooOld`]. The next call tries again.
pub fn boot_with_counter(
    devices: &mut [&mut dyn Flash],
    layout: &Layout,
    anchors: &[TrustAnchor],
    counter: &mut dyn SecurityCounter,
    buffer: &mut Buffer<'_>,
) -> Result<Start, Error> {
    let limits = Limits {
        lowest: counter.read()?,
        highest: counter.highest(),
    };
    let trusted = Trusted { anchors, limits };
    let (start, settled) = run_boot(devices, layout, &trusted, buffer)?;
    let Some(ImageCounter(value)) = settled.filter(|image| image.0 > limits.lowest) else {
        return Ok(start);
    };
    match raise(devices, layout, &trusted, counter, value, buffer) {
        Ok(()) => Ok(start),
        Err(Error::PowerLoss) => Err(Error::PowerLoss),
        Err(error) => Ok(start.with_counter_error(error)),
    }
}

/// Raise the counter of the device to that of the image in the primary slot.
fn raise(
    devices: &mut [&mut dyn Flash],
    layout: &Layout,
    trusted: &Trusted<'_>,
    counter: &mut dyn SecurityCounter,
    value: u64,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    // To raise it as far as it goes would not help, and could use up fuses.
    if value > trusted.limits.highest {
        return Err(Error::Device);
    }
    // The value was read from flash after it was authenticated. If that one read was wrong,
    // no image might ever be allowed again, so it must not be enough.
    let ImageCounter(again) = read_counter_again(devices, layout, trusted, buffer)?;
    if again != value {
        return Err(Error::NotAuthenticated);
    }
    counter.raise(value)
}

/// For the unit tests that all of the levels have. The counter is always 0 at first.
#[cfg(test)]
pub fn boot(
    devices: &mut [&mut dyn Flash],
    layout: &Layout,
    anchors: &[TrustAnchor],
    buffer: &mut Buffer<'_>,
) -> Result<Start, Error> {
    struct Zero;

    impl SecurityCounter for Zero {
        fn read(&mut self) -> Result<u64, Error> {
            Ok(0)
        }

        fn raise(&mut self, value: u64) -> Result<(), Error> {
            assert!(value > 0);
            Ok(())
        }

        fn highest(&self) -> u64 {
            u64::MAX
        }
    }

    boot_with_counter(devices, layout, anchors, &mut Zero, buffer)
}
