// SPDX-License-Identifier: Apache-2.0

//! A swap that has not been prepared. It is a new one, so the counters are compared if
//! the level of rollback protection says so.

use super::*;
use crate::front_end::{FrontEnd, TrustAnchor};
use crate::rollback::{Limits, OldCounter};

type Counter = Result<u64, Error>;

fn digest(data: &[u8]) -> Digest {
    let mut hasher = DigestHasher::like(&Digest::Sha256([0; 32]));
    hasher.update(data);
    hasher.finish()
}

/// The list has all of the image. The commands are for only a part of it.
fn anchor(first: u8, counter: Counter) -> TrustAnchor {
    let anchor = TrustAnchor::new(digest(&image(first)), 2 * PAGE as u32, 0);
    match counter {
        Ok(counter) => anchor.with_counter(counter),
        Err(error) => anchor.with_failing_counter(error),
    }
}

fn commands() -> Vec<Command> {
    let content = &image(100)[CONTENT.offset as usize..][..CONTENT.size as usize];
    synthesize(Sequence::Install, digest(content), CONTENT.size)
}

impl Setup {
    fn requested() -> Self {
        let mut setup = Setup::new();
        setup.flash.data[UPGRADE_SLOT + 2 * PAGE..].fill(0xff);
        setup
    }

    /// Run commands to install the new image, and say whether it was. These are the
    /// counters of the old image and of the new one. `damaged` is changed after they were
    /// opened.
    fn prepare(
        &mut self,
        commands: &[Command],
        [old, new]: [Counter; 2],
        damaged: Option<usize>,
    ) -> (Started, bool) {
        let (front_end, old) = self.with_layout(|devices, layout, buffer| {
            let pages = Pages::from_layout(layout).unwrap();
            let image = ImageView::primary(&pages, Reading::Stable);
            let front_end = FrontEnd::open(devices, &image, &[anchor(1, old)], buffer).unwrap();
            let old = OldCounter::read(&front_end, devices, Some(image)).unwrap();
            let image = ImageView::requested(&pages);
            let front_end = FrontEnd::open(devices, &image, &[anchor(100, new)], buffer).unwrap();
            (front_end, old)
        });
        if let Some(offset) = damaged {
            self.flash.data[offset] ^= 1;
        }
        self.with_layout(|devices, layout, buffer| {
            let upgrade = Upgrade::open(devices, layout, buffer).unwrap();
            let pages = Pages::from_layout(layout).unwrap();
            let image = ImageView::requested(&pages);
            let check = Check::for_new(&front_end, &Limits::ANY, old);
            let pending = PendingSwap::new(&upgrade, Begin::Prepare(layout, SIZES), check);
            let mut executor = Executor::for_install(CONTENT, image, pending);
            let result = run(&mut executor, devices, commands, buffer);
            (result, executor.has_swapped())
        })
    }

    fn has_swapped(&self) -> bool {
        let data = &self.flash.data;
        data[PRIMARY_SLOT..][..2 * PAGE] == image(100)
            && data[UPGRADE_SLOT + PAGE..][..2 * PAGE] == image(1)
    }
}

/// It needs a match as well, and nothing is written before that.
#[test]
fn preparing_needs_a_match_on_the_source() {
    let counters = [Ok(1), Ok(2)];
    let mut setup = Setup::requested();
    let result = setup.prepare(&commands(), counters, None);
    assert_eq!(result, (Ok(None), true));
    assert!(setup.has_swapped());

    // Without the command that compares the digest, or with the wrong image.
    let mut without = commands();
    without.retain(|command| !matches!(command, Command::ImageMatch));
    let mut setup = Setup::requested();
    let result = setup.prepare(&without, counters, None);
    assert_eq!(result, (Err(Error::CommandRefused), false));
    assert_eq!(setup.flash.changes, 0);
    let result = setup.prepare(&commands(), counters, Some(UPGRADE_SLOT + PAGE));
    assert_eq!(result, (Err(Error::NotAuthenticated), false));
    assert_eq!(setup.flash.changes, 0);
}

/// Equal and lower ones are refused before anything is written, but only with the
/// comparison. The counter of the device is 0 here, which allows all of them. It still has
/// to be possible to read that of the image.
#[test]
fn preparing_can_need_a_higher_counter() {
    let is_compared = cfg!(feature = "rollback-comparison");
    for (counters, expected) in [
        ([Ok(1), Ok(2)], Ok(None)),
        ([Ok(2), Ok(2)], Err(Error::TooOld)),
        ([Ok(2), Ok(1)], Err(Error::TooOld)),
        ([Ok(0), Err(Error::Device)], Err(Error::Device)),
    ] {
        let is_checked =
            is_compared || (cfg!(feature = "rollback-counter") && counters[1].is_err());
        let expected = if is_checked { expected } else { Ok(None) };
        let mut setup = Setup::requested();
        let result = setup.prepare(&commands(), counters, None);
        assert_eq!(result, (expected, expected.is_ok()), "{counters:?}");
        assert_eq!(setup.has_swapped(), expected.is_ok(), "{counters:?}");
        assert_eq!(setup.flash.changes == 0, expected.is_err(), "{counters:?}");
    }
}
