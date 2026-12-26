// SPDX-License-Identifier: Apache-2.0

//! What the bootloader does.

use crate::buffer::Buffer;
use crate::command::Sequence;
use crate::error::Error;
use crate::executor::{Executor, PendingSwap};
use crate::flash::Flash;
use crate::front_end::{FrontEnd, TrustAnchor};
use crate::image::ImageView;
use crate::layout::Layout;
use crate::marks::Mark;
use crate::pages::{Pages, Reading};
use crate::swap::{Direction, Swap};
use crate::upgrade::{Task, Upgrade};

pub use crate::executor::Start;

/// Install, resume, finish or revert an upgrade, as the table and the marks in
/// the upgrade slot say, and then find where to start the image in the primary
/// slot. `docs/swap.md` describes the first decision, and `docs/security.md`
/// what is done if an image is not accepted.
///
/// The image to start is always authenticated by one of the `anchors`, after
/// the last write. The caller must not start anything else.
///
/// Before any page changes, the image that the primary slot will end up with is
/// authenticated, and every page is compared with the table. If either is
/// wrong, no page changes, and the image in the primary slot is started if it
/// can be.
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
    let upgrade = match Upgrade::open(devices, layout, buffer) {
        Err(Error::InvalidTable) => return Ok(Reading::Stable),
        result => result?,
    };
    let Task::Swap(direction) = upgrade.task() else {
        upgrade.settle(devices, buffer)?;
        return Ok(Reading::Stable);
    };

    let (before, after) = match direction {
        Direction::Install => (Mark::Started, Mark::Testing),
        Direction::Revert => (Mark::Revert, Mark::Finished),
    };
    if install(devices, &upgrade, direction, before, anchors, buffer)? {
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

/// Swap in one direction, if the image that this puts in the primary slot is
/// authentic and every page is what the table says. The result is `false` if
/// not, and nothing has changed. `mark` is what to record before the first page
/// changes.
///
/// If this fails, the primary slot may have parts of both images.
fn install(
    devices: &mut [&mut dyn Flash],
    upgrade: &Upgrade,
    direction: Direction,
    mark: Mark,
    anchors: &[TrustAnchor],
    buffer: &mut Buffer<'_>,
) -> Result<bool, Error> {
    let table = upgrade.table();
    let swap = Swap::find(devices, table, direction, buffer)?;
    let image = ImageView::swapped(table.pages(), direction.target(), swap.progress());
    let front_end = match FrontEnd::open(devices, &image, anchors, buffer) {
        Err(error) if is_wrong(error) => return Ok(false),
        result => result?,
    };
    let pending = PendingSwap::new(upgrade, swap, mark);
    let mut executor = Executor::for_install(front_end.content(), image, pending);
    let result = run(
        devices,
        &front_end,
        Sequence::Install,
        &mut executor,
        buffer,
    );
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
