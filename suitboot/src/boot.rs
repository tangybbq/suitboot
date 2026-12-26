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
use crate::pages::{Pages, Reading};
use crate::swap::{Direction, Swap};
use crate::table::Table;
use crate::upgrade::{Task, Upgrade};

pub use crate::executor::Start;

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
    let pages = Pages::from_layout(devices, layout)?;
    let reading = match upgrade(devices, layout, &pages, anchors, buffer) {
        Err(Error::PowerLoss) => return Err(Error::PowerLoss),
        // Whatever went wrong, there may still be a good image there. It is
        // not known what the failure left behind.
        Err(_) => Reading::Unstable,
        Ok(reading) => reading,
    };
    find_start(devices, &pages, reading, anchors, buffer)
}

/// Do everything that changes flash. The result is what is known about the
/// primary slot after it.
fn upgrade(
    devices: &mut [&mut dyn Flash],
    layout: &Layout,
    pages: &Pages,
    anchors: &[TrustAnchor],
    buffer: &mut Buffer<'_>,
) -> Result<Reading, Error> {
    let upgrade = Upgrade::open(devices, layout, buffer)?;
    let Task::Swap(direction) = upgrade.task() else {
        upgrade.settle(devices, buffer)?;
        return Ok(Reading::Stable);
    };

    let (is_done, after) = match direction {
        Direction::Install => (
            install(devices, layout, pages, &upgrade, anchors, buffer)?,
            Mark::Testing,
        ),
        Direction::Revert => (
            revert(devices, layout, &upgrade, anchors, buffer)?,
            Mark::Finished,
        ),
    };
    if is_done {
        upgrade.write(devices, after, buffer)?;
        return Ok(Reading::Stable);
    }

    // What the marks ask for is wrong, and nothing has changed yet. If the
    // primary slot has a good image, leave it alone, and the request is over.
    // If not, there is nothing to start, and nothing is written.
    let _ = find_start(devices, pages, Reading::Unstable, anchors, buffer)?;
    finish(devices, &upgrade, buffer)?;
    Ok(Reading::Unstable)
}

/// Whether an error shows that something is wrong with an image, its metadata
/// or the table. It would be just as wrong at the next boot. Any other error
/// may only be from the device, or from the crypto library.
fn is_wrong(error: Error) -> bool {
    matches!(
        error,
        Error::NotAuthenticated | Error::PageMismatch | Error::CommandRefused | Error::ImageBounds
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

/// Install the new image. The result is as for [`swap`].
fn install(
    devices: &mut [&mut dyn Flash],
    layout: &Layout,
    pages: &Pages,
    upgrade: &Upgrade,
    anchors: &[TrustAnchor],
    buffer: &mut Buffer<'_>,
) -> Result<bool, Error> {
    let table = open_table(devices, layout, buffer)?;
    if let Some(table) = &table {
        // "Started" may only have been lost, as another mark was to replace it.
        // The pages may then have been swapped, and the table can no longer be
        // made from them.
        if upgrade.has(Mark::Started) || Swap::has_started(devices, table, buffer)? {
            let swap = Swap::find(devices, table, Direction::Install, buffer)?;
            return resume(devices, upgrade, swap, Mark::Started, anchors, buffer);
        }
    } else if upgrade.has(Mark::Started) {
        // The table is complete before this is written, so it was not lost to a
        // power loss.
        return Ok(false);
    }

    let image = ImageView::requested(pages);
    let front_end = match FrontEnd::open(devices, &image, anchors, buffer) {
        Err(error) if is_wrong(error) => return Ok(false),
        result => result?,
    };
    if front_end.size() > image.size() {
        return Ok(false);
    }
    // The old image may be damaged, or there may be none. It is only needed for
    // its size, and nothing smaller is then known to be enough.
    let old = ImageView::primary(pages, Reading::Unstable);
    let old_count = match FrontEnd::open(devices, &old, anchors, buffer) {
        Err(error) if is_wrong(error) => pages.largest_count(),
        result => pages.count_for(result?.size()),
    };
    let count = pages.count_for(front_end.size()).max(old_count);
    let pending = PendingSwap::new(upgrade, Begin::Prepare(layout, count));
    swap(devices, &front_end, image, pending, buffer)
}

/// Put the old image back. The result is as for [`swap`].
fn revert(
    devices: &mut [&mut dyn Flash],
    layout: &Layout,
    upgrade: &Upgrade,
    anchors: &[TrustAnchor],
    buffer: &mut Buffer<'_>,
) -> Result<bool, Error> {
    let Some(table) = open_table(devices, layout, buffer)? else {
        return Ok(false);
    };
    let swap = Swap::find(devices, &table, Direction::Revert, buffer)?;
    resume(devices, upgrade, swap, Mark::Revert, anchors, buffer)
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
    anchors: &[TrustAnchor],
    buffer: &mut Buffer<'_>,
) -> Result<bool, Error> {
    let image = found.image();
    let front_end = match FrontEnd::open(devices, &image, anchors, buffer) {
        Err(error) if is_wrong(error) => return Ok(false),
        result => result?,
    };
    let pending = PendingSwap::new(upgrade, Begin::Resume(found, mark));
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

/// Authenticate the image in the primary slot, and find where to start it.
fn find_start(
    devices: &mut [&mut dyn Flash],
    pages: &Pages,
    reading: Reading,
    anchors: &[TrustAnchor],
    buffer: &mut Buffer<'_>,
) -> Result<Start, Error> {
    let image = ImageView::primary(pages, reading);
    let front_end = FrontEnd::open(devices, &image, anchors, buffer)?;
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
    let start = run(devices, &front_end, Sequence::Invoke, &mut executor, buffer)?;
    start.ok_or(Error::CommandRefused)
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
        let matched = executor.matched();
        let next = front_end.next(&mut commands, devices, matched.as_ref(), buffer)?;
        let Some(command) = next else {
            return Ok(None);
        };
        let start = executor.execute(devices, &command, buffer)?;
        if start.is_some() {
            return Ok(start);
        }
    }
}
