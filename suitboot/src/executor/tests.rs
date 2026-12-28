// SPDX-License-Identifier: Apache-2.0

//! What runs the cases on the Rust.

extern crate std;

use std::vec::Vec;

use super::*;
use crate::command::{Sequence, Synthesized};
use crate::digest::Digest;
use crate::layout::{Layout, Slot};
use crate::pages::Pages;
use crate::swap::Direction;
use crate::table::{self, Table};
use crate::test_flash::TestFlash;

mod cases;

use cases::{CONTENT, PAGE, PRIMARY_SLOT, UPGRADE_SLOT, image};

/// Where an image starts: the device, and the offset in it.
type Started = Result<Option<(usize, u32)>, Error>;

/// Both images fill two pages.
const SIZES: Sizes = Sizes::new(2 * PAGE as u32, 2 * PAGE as u32);

struct Setup {
    flash: TestFlash,
}

/// Run commands up to the first that fails, or that starts the image.
fn run(
    executor: &mut Executor<'_>,
    devices: &mut [&mut dyn Flash],
    commands: &[Command],
    buffer: &mut Buffer<'_>,
) -> Started {
    for command in commands {
        if let Some(start) = executor.execute(devices, command, buffer)? {
            return Ok(Some((start.device(), start.offset())));
        }
    }
    Ok(None)
}

fn synthesize(sequence: Sequence, digest: Digest, size: u32) -> Vec<Command> {
    let mut synthesized = Synthesized::new(sequence, digest, size);
    std::iter::from_fn(|| synthesized.next()).collect()
}

impl Setup {
    /// An upgrade that has been prepared, from image 1 to image 100.
    fn new() -> Self {
        let mut flash = TestFlash::new(PAGE as u32, 8);
        flash.data[PRIMARY_SLOT..][..2 * PAGE].copy_from_slice(&image(1));
        flash.data[UPGRADE_SLOT..][..2 * PAGE].copy_from_slice(&image(100));
        flash.data[UPGRADE_SLOT + 2 * PAGE..][..PAGE].copy_from_slice(&image(1)[PAGE..]);
        let mut setup = Setup { flash };
        setup.with_layout(|devices, layout, buffer| {
            table::write(devices, layout, &SIZES, buffer).unwrap();
        });
        setup.flash.changes = 0;
        setup
    }

    fn with_layout<R>(
        &mut self,
        call: impl FnOnce(&mut [&mut dyn Flash], &Layout, &mut Buffer<'_>) -> R,
    ) -> R {
        let devices: &mut [&mut dyn Flash] = &mut [&mut self.flash];
        let primary = Slot::new(0, PRIMARY_SLOT as u32, 2 * PAGE as u32);
        let upgrade = Slot::new(0, UPGRADE_SLOT as u32, 13 * PAGE as u32);
        let layout = Layout::new(devices, primary, upgrade).unwrap();
        // Only a page of this is used, but a signature may need more.
        let mut data = [0; 2 * PAGE];
        let mut buffer = Buffer::new(&layout, &mut data).unwrap();
        call(devices, &layout, &mut buffer)
    }

    /// Run commands for the image in the primary slot.
    fn primary(&mut self, content: Content, commands: &[Command]) -> Started {
        self.with_layout(|devices, layout, buffer| {
            let pages = Pages::from_layout(layout).unwrap();
            let image = ImageView::primary(&pages, Reading::Stable);
            let mut executor = Executor::for_primary(content, image);
            run(&mut executor, devices, commands, buffer)
        })
    }

    /// Whether the front end is told that the image in the primary slot matches,
    /// after commands that succeed.
    fn matches(&mut self, commands: &[Command]) -> bool {
        self.with_layout(|devices, layout, buffer| {
            let pages = Pages::from_layout(layout).unwrap();
            let image = ImageView::primary(&pages, Reading::Stable);
            let mut executor = Executor::for_primary(CONTENT, image);
            let result = run(&mut executor, devices, commands, buffer);
            assert_eq!(result, Ok(None));
            executor.matched().is_some()
        })
    }

    /// Run commands to install the new image, and say whether it was.
    fn install(&mut self, commands: &[Command]) -> (Started, bool) {
        self.with_layout(|devices, layout, buffer| {
            let upgrade = Upgrade::open(devices, layout, buffer).unwrap();
            let table = Table::open(devices, layout, buffer).unwrap();
            let swap = Swap::find(devices, &table, Direction::Install, buffer).unwrap();
            let image = swap.image();
            let pending = PendingSwap::new(
                &upgrade,
                Begin::Resume(swap, Mark::Started),
                Check::nothing(),
            );
            let mut executor = Executor::for_install(CONTENT, image, pending);
            let result = run(&mut executor, devices, commands, buffer);
            (result, executor.has_swapped())
        })
    }
}

// This needs the front ends of both images, so it is only for that format.
#[cfg(feature = "front-end-test")]
mod prepare;
