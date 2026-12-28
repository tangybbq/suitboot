// SPDX-License-Identifier: Apache-2.0

//! The unit tests of the executor in Rust, on the one in C. Both are private.

use sim::internals::{
    Command, Content, PRIMARY, Parameters, Run, Sequence, UPGRADE, run_commands, synthesize,
};
use sim::{CCode, Implementation, Slots};
use suitboot::digest::{Digest, DigestHasher};
use suitboot::flash::{Error, Flash};
use suitboot::layout::Slot;
use suitboot::table::Sizes;

use crate::test_flash::TestFlash;

#[path = "../../../suitboot/src/executor/tests/cases.rs"]
mod cases;

use cases::{CONTENT, PAGE, PRIMARY_SLOT, UPGRADE_SLOT, image};

/// Where an image starts: the device, and the offset in it.
type Started = Result<Option<(usize, u32)>, Error>;

struct Setup {
    flash: TestFlash,
}

fn slots() -> Slots {
    Slots::new(
        Slot::new(0, PRIMARY_SLOT as u32, 2 * PAGE as u32),
        Slot::new(0, UPGRADE_SLOT as u32, 13 * PAGE as u32),
    )
}

impl Setup {
    /// An upgrade that was requested, from image 1 to image 100.
    fn new() -> Self {
        let mut flash = TestFlash::new(PAGE as u32, 8);
        flash.data[PRIMARY_SLOT..][..2 * PAGE].copy_from_slice(&image(1));
        flash.data[UPGRADE_SLOT..][..2 * PAGE].copy_from_slice(&image(100));
        flash.data[UPGRADE_SLOT + 2 * PAGE..][..PAGE].copy_from_slice(&image(1)[PAGE..]);
        let devices: &mut [&mut dyn Flash] = &mut [&mut flash];
        CCode
            .write_table(
                devices,
                &slots(),
                Sizes::new(2 * PAGE as u32, 2 * PAGE as u32),
                &mut [0; PAGE],
            )
            .unwrap();
        flash.changes = 0;
        Setup { flash }
    }

    fn run(&mut self, is_install: bool, content: Content, commands: &[Command]) -> (Started, Run) {
        let devices: &mut [&mut dyn Flash] = &mut [&mut self.flash];
        let buffer = &mut [0; PAGE];
        let run = run_commands(devices, &slots(), buffer, is_install, content, commands);
        let started = run
            .result
            .map(|start| start.map(|start| (start.device(), start.offset())));
        (started, run)
    }

    /// Run commands for the image in the primary slot.
    fn primary(&mut self, content: Content, commands: &[Command]) -> Started {
        self.run(false, content, commands).0
    }

    /// Run commands to install the new image, and say whether it was.
    fn install(&mut self, commands: &[Command]) -> (Started, bool) {
        let (started, run) = self.run(true, CONTENT, commands);
        (started, run.has_swapped)
    }

    /// Whether the front end is told that the image in the primary slot matches,
    /// after commands that succeed.
    fn matches(&mut self, commands: &[Command]) -> bool {
        let (started, run) = self.run(false, CONTENT, commands);
        assert_eq!(started, Ok(None));
        run.matches
    }
}
