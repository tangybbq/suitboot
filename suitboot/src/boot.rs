// SPDX-License-Identifier: Apache-2.0

//! What the bootloader does.

use crate::buffer::Buffer;
use crate::command::Sequence;
use crate::error::Error;
use crate::executor::{Begin, Executor, PendingSwap};
use crate::flash::Flash;
use crate::front_end::{FrontEnd, TrustAnchor};
use crate::image::ImageView;
use crate::layout::Layout;
use crate::marks::Mark;
use crate::pages::{Pages, Reading, Sizes};
use crate::rollback::{Check, ImageCounter, Limits, OldCounter};
use crate::swap::{Direction, Swap};
use crate::table::Table;
use crate::upgrade::{Task, Upgrade};

pub use crate::executor::Start;

#[cfg(any(not(feature = "rollback-counter"), test))]
pub use crate::rollback::boot;
#[cfg(feature = "rollback-counter")]
pub use crate::rollback::boot_with_counter;

/// What makes the bootloader accept an image.
#[derive(Debug)]
pub(crate) struct Trusted<'a> {
    /// The image has to be authenticated by one of these.
    pub(crate) anchors: &'a [TrustAnchor],
    /// What the device allows. No image is started without this.
    pub(crate) limits: Limits,
}

/// Do what the entry point of each level of rollback protection describes.
///
/// The result also has the counter of the image to start, if no upgrade was under way when
/// this boot started, and the marks that say so are complete. Then nothing can ask for an
/// older image, now or on a later boot. A boot that ends an upgrade does not give this,
/// but the one after it does.
pub(crate) fn run_boot(
    devices: &mut [&mut dyn Flash],
    layout: &Layout,
    trusted: &Trusted<'_>,
    buffer: &mut Buffer<'_>,
) -> Result<(Start, Option<ImageCounter>), Error> {
    let pages = Pages::from_layout(layout)?;
    let (reading, is_settled) = match upgrade(devices, layout, &pages, trusted, buffer) {
        Err(Error::PowerLoss) => return Err(Error::PowerLoss),
        // Whatever went wrong, there may still be a good image there. It is
        // not known what the failure left behind.
        Err(_) => (Reading::Unstable, false),
        Ok(done) => done,
    };
    let (start, counter) = find_start(devices, &pages, reading, trusted, buffer)?;
    Ok((start, is_settled.then_some(counter)))
}

/// Authenticate the image in the primary slot once more, and give its counter. This is only
/// for when [`run_boot`] gave one, and nothing was written since.
#[cfg(feature = "rollback-counter")]
pub(crate) fn read_counter_again(
    devices: &mut [&mut dyn Flash],
    layout: &Layout,
    trusted: &Trusted<'_>,
    buffer: &mut Buffer<'_>,
) -> Result<ImageCounter, Error> {
    let pages = Pages::from_layout(layout)?;
    check_primary(devices, &pages, Reading::Stable, trusted, buffer).map(|(_, _, counter)| counter)
}

/// Do everything that changes flash. The result is what is known about the
/// primary slot after it, and whether nothing but the marks had to be settled.
fn upgrade(
    devices: &mut [&mut dyn Flash],
    layout: &Layout,
    pages: &Pages,
    trusted: &Trusted<'_>,
    buffer: &mut Buffer<'_>,
) -> Result<(Reading, bool), Error> {
    let upgrade = Upgrade::open(devices, layout, buffer)?;
    let after = match upgrade.task() {
        Task::Settle => {
            upgrade.settle(devices, buffer)?;
            return Ok((Reading::Stable, true));
        }
        Task::Swap(Direction::Install) => {
            install(devices, layout, pages, &upgrade, trusted, buffer)?
        }
        Task::Swap(Direction::Revert) => {
            revert(devices, layout, &upgrade, trusted, buffer)?.then_some(Mark::Finished)
        }
        Task::Replace => match open_requested(devices, pages, trusted, buffer)? {
            Some(front_end) => replace(devices, pages, &upgrade, &front_end, trusted, buffer)?,
            None => None,
        },
    };
    if let Some(after) = after {
        upgrade.write(devices, after, buffer)?;
        return Ok((Reading::Stable, false));
    }

    // What the marks ask for is wrong, and nothing has changed yet. If the
    // primary slot has a good image, leave it alone, and the request is over.
    // If not, there is nothing to start, and nothing is written.
    let _ = find_start(devices, pages, Reading::Unstable, trusted, buffer)?;
    finish(devices, &upgrade, buffer)?;
    Ok((Reading::Unstable, false))
}

/// Whether an error shows that something is wrong with an image, its metadata
/// or the table. It would be just as wrong at the next boot. Any other error
/// may only be from the device, or from the crypto library.
fn is_wrong(error: Error) -> bool {
    matches!(
        error,
        Error::NotAuthenticated
            | Error::PageMismatch
            | Error::CommandRefused
            | Error::ImageBounds
            | Error::TooOld
    )
}

/// Record that nothing more is to be done, so that the application can clean
/// up. The image can be started whether or not that works.
fn finish(
    devices: &mut [&mut dyn Flash],
    upgrade: &Upgrade,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    match upgrade.write(devices, Mark::Finished, buffer) {
        Err(Error::PowerLoss) => Err(Error::PowerLoss),
        _ => Ok(()),
    }
}

/// Install the new image. The result is the mark to write after it, or `None` if
/// something is wrong, and nothing has changed.
///
/// The old image is kept if it could be started. If not, the new one replaces it.
fn install(
    devices: &mut [&mut dyn Flash],
    layout: &Layout,
    pages: &Pages,
    upgrade: &Upgrade,
    trusted: &Trusted<'_>,
    buffer: &mut Buffer<'_>,
) -> Result<Option<Mark>, Error> {
    let table = open_table(devices, layout, buffer)?;
    let mut is_refused = false;
    if let Some(table) = &table {
        // "Started" may only have been lost, as another mark was to replace it.
        // The pages may then have been swapped, and the table can no longer be
        // made from them.
        let has_mark = upgrade.has(Mark::Started);
        if has_mark || Swap::has_started(devices, table, buffer)? {
            // Without the mark, the table may only be left from before the old image
            // was damaged, so a refusal can lead to a replace. That loses the old
            // image, so one wrong read must not be enough for it.
            for _ in 0..2 {
                let swap = Swap::find(devices, table, Direction::Install, buffer)?;
                if resume(devices, upgrade, swap, Mark::Started, trusted, buffer)? {
                    return Ok(Some(Mark::Testing));
                }
                if has_mark {
                    return Ok(None);
                }
            }
            is_refused = true;
        }
    } else if upgrade.has(Mark::Started) {
        // The table is complete before this is written, so it was not lost to a
        // power loss.
        return Ok(None);
    }

    let Some(front_end) = open_requested(devices, pages, trusted, buffer)? else {
        return Ok(None);
    };
    let old = match find_old(devices, pages, trusted, buffer) {
        // It could be started, so it is not replaced. But what the new image has to be
        // compared with is wrong.
        Err(error) if is_wrong(error) => return Ok(None),
        result => result?,
    };
    let Some(old) = old else {
        return replace(devices, pages, upgrade, &front_end, trusted, buffer);
    };
    if is_refused {
        // The table is wrong, but there is an image to start.
        return Ok(None);
    }
    let sizes = Sizes::new(old.size, front_end.size());
    let check = Check::for_new(&front_end, &trusted.limits, old.counter);
    let pending = PendingSwap::new(upgrade, Begin::Prepare(layout, sizes), check);
    let image = ImageView::requested(pages);
    let is_done = swap(devices, &front_end, image, pending, buffer)?;
    Ok(is_done.then_some(Mark::Testing))
}

/// Open the new image where the application put it. The result is `None` if it
/// cannot be accepted, or does not fit.
fn open_requested(
    devices: &[&mut dyn Flash],
    pages: &Pages,
    trusted: &Trusted<'_>,
    buffer: &mut Buffer<'_>,
) -> Result<Option<FrontEnd>, Error> {
    let image = ImageView::requested(pages);
    match FrontEnd::open(devices, &image, trusted.anchors, buffer) {
        Err(error) if is_wrong(error) => Ok(None),
        result => {
            result.map(|front_end| Some(front_end).filter(|it| pages.has_room_for(it.size())))
        }
    }
}

/// What a new swap needs to know of the old image.
#[derive(Clone, Copy, Debug)]
struct Old {
    size: u32,
    counter: OldCounter,
}

/// Authenticate the old image. The result is `None` if there is none that could be
/// started. That one is lost, so one wrong read must not be enough for it.
///
/// If it could be started, but what has to be known of it is wrong, this fails with an
/// error that [`is_wrong`] includes. Nothing else here does.
fn find_old(
    devices: &mut [&mut dyn Flash],
    pages: &Pages,
    trusted: &Trusted<'_>,
    buffer: &mut Buffer<'_>,
) -> Result<Option<Old>, Error> {
    for _ in 0..2 {
        match check_primary(devices, pages, Reading::Unstable, trusted, buffer) {
            Err(error) if is_wrong(error) => (),
            result => {
                let (front_end, executor, _) = result?;
                return Ok(Some(Old {
                    size: front_end.size(),
                    counter: OldCounter::read(&front_end, devices, executor.matched())?,
                }));
            }
        }
    }
    Ok(None)
}

/// Copy the new image over what the primary slot has. There is then nothing to go
/// back to, so it is not tested. The result is as for [`install`].
fn replace(
    devices: &mut [&mut dyn Flash],
    pages: &Pages,
    upgrade: &Upgrade,
    front_end: &FrontEnd,
    trusted: &Trusted<'_>,
    buffer: &mut Buffer<'_>,
) -> Result<Option<Mark>, Error> {
    let check = Check::for_replace(front_end, &trusted.limits);
    let pending = PendingSwap::new(upgrade, Begin::Replace(front_end.size()), check);
    let image = ImageView::requested(pages);
    let is_done = swap(devices, front_end, image, pending, buffer)?;
    Ok(is_done.then_some(Mark::Finished))
}

/// Put the old image back. The result is as for [`swap`].
fn revert(
    devices: &mut [&mut dyn Flash],
    layout: &Layout,
    upgrade: &Upgrade,
    trusted: &Trusted<'_>,
    buffer: &mut Buffer<'_>,
) -> Result<bool, Error> {
    let Some(table) = open_table(devices, layout, buffer)? else {
        return Ok(false);
    };
    let swap = Swap::find(devices, &table, Direction::Revert, buffer)?;
    resume(devices, upgrade, swap, Mark::Revert, trusted, buffer)
}

/// Open the table, if there is one that is valid.
fn open_table(
    devices: &[&mut dyn Flash],
    layout: &Layout,
    buffer: &mut Buffer<'_>,
) -> Result<Option<Table>, Error> {
    match Table::open(devices, layout, buffer) {
        Err(Error::InvalidTable) => Ok(None),
        result => result.map(Some),
    }
}

/// Do a swap that has a table. `mark` is what to record before the next page
/// changes. The result is as for [`swap`].
fn resume(
    devices: &mut [&mut dyn Flash],
    upgrade: &Upgrade,
    found: Swap<'_>,
    mark: Mark,
    trusted: &Trusted<'_>,
    buffer: &mut Buffer<'_>,
) -> Result<bool, Error> {
    let image = found.image();
    let front_end = match FrontEnd::open(devices, &image, trusted.anchors, buffer) {
        Err(error) if is_wrong(error) => return Ok(false),
        result => result?,
    };
    // The bootloader made the table from this. If it says something else, the swap
    // would not end with this image, or would read past the end of it.
    if front_end.size() != image.size() {
        return Ok(false);
    }
    let check = Check::for_resume(&front_end, &trusted.limits);
    let pending = PendingSwap::new(upgrade, Begin::Resume(found, mark), check);
    swap(devices, &front_end, image, pending, buffer)
}

/// Swap, if the image that this puts in the primary slot is authentic, and so is
/// everything else that the swap needs. The result is `false` if something is
/// wrong, and nothing has changed.
///
/// If this fails, the primary slot may have parts of both images.
fn swap<'a>(
    devices: &mut [&mut dyn Flash],
    front_end: &FrontEnd,
    image: ImageView<'a>,
    pending: PendingSwap<'a>,
    buffer: &mut Buffer<'_>,
) -> Result<bool, Error> {
    let mut executor = Executor::for_install(front_end.content(), image, pending);
    let result = run(devices, front_end, Sequence::Install, &mut executor, buffer);
    let result = match result {
        Ok(None) if executor.has_swapped() => return Ok(true),
        // It has to do a swap, and cannot start the image.
        Ok(_) => Err(Error::CommandRefused),
        Err(error) => Err(error),
    };
    match result {
        Err(error) if is_wrong(error) && !executor.has_written() => Ok(false),
        result => result,
    }
}

/// Authenticate the image in the primary slot, and find where to start it. The result also
/// has its counter.
fn find_start(
    devices: &mut [&mut dyn Flash],
    pages: &Pages,
    reading: Reading,
    trusted: &Trusted<'_>,
    buffer: &mut Buffer<'_>,
) -> Result<(Start, ImageCounter), Error> {
    let (front_end, mut executor, counter) =
        check_primary(devices, pages, reading, trusted, buffer)?;
    let start = run(devices, &front_end, Sequence::Invoke, &mut executor, buffer)?;
    Ok((start.ok_or(Error::CommandRefused)?, counter))
}

/// Authenticate the image in the primary slot, and check that the device allows it. The
/// result can be used to start it.
fn check_primary<'a>(
    devices: &mut [&mut dyn Flash],
    pages: &'a Pages,
    reading: Reading,
    trusted: &Trusted<'_>,
    buffer: &mut Buffer<'_>,
) -> Result<(FrontEnd, Executor<'a>, ImageCounter), Error> {
    let image = ImageView::primary(pages, reading);
    let front_end = FrontEnd::open(devices, &image, trusted.anchors, buffer)?;
    let mut executor = Executor::for_primary(front_end.content(), image);
    let ended = run(
        devices,
        &front_end,
        Sequence::Validate,
        &mut executor,
        buffer,
    )?;
    if ended.is_some() {
        return Err(Error::CommandRefused);
    }
    let counter = (trusted.limits).check_start(&front_end, devices, executor.matched())?;
    Ok((front_end, executor, counter))
}

/// Run one sequence. The result is where to start the image, if there was a
/// command to do that.
fn run(
    devices: &mut [&mut dyn Flash],
    front_end: &FrontEnd,
    sequence: Sequence,
    executor: &mut Executor<'_>,
    buffer: &mut Buffer<'_>,
) -> Result<Option<Start>, Error> {
    let mut commands = front_end.commands(sequence);
    loop {
        let image = executor.image().ok_or(Error::CommandRefused)?;
        let matches = executor.matched().is_some();
        let next = front_end.next(&mut commands, devices, &image, matches, buffer)?;
        let Some(command) = next else {
            return Ok(None);
        };
        let start = executor.execute(devices, &command, buffer)?;
        if start.is_some() {
            return Ok(start);
        }
    }
}

#[cfg(all(test, feature = "front-end-test"))]
pub(crate) mod tests;
