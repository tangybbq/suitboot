// SPDX-License-Identifier: Apache-2.0

//! Which image the front end is given each time that it is asked for a command,
//! and whether it is told that the image matches.
//!
//! This is used twice, so that both implementations have the same cases: in the
//! unit tests of this crate, and in `sim/tests/sim/boot.rs`, which runs the C.
//! The module that it is in has the types, and functions to boot and to request
//! an upgrade. It calls [`watch`] with what the front end is given.

use std::cell::RefCell;

use super::*;

pub(crate) const PAGE: usize = 64;

/// The images fill the primary slot. The upgrade slot has room for one more
/// page, and for the trailer.
const PAGES: usize = 3;
const PRIMARY_SLOT: usize = PAGE;
const UPGRADE_SLOT: usize = PRIMARY_SLOT + PAGES * PAGE;

fn slots() -> [Slot; 2] {
    [
        Slot::new(0, PRIMARY_SLOT as u32, (PAGES * PAGE) as u32),
        Slot::new(0, UPGRADE_SLOT as u32, (12 * PAGE) as u32),
    ]
}

/// What the front end was given for one command.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Given {
    /// The image that all of it is, or `None` if it is none of them.
    image: Option<u8>,
    /// Where each page of that was, in the device.
    places: [usize; PAGES],
    matches: bool,
}

/// What happened in a boot.
#[derive(Default)]
struct Log {
    /// The offset and length of each read.
    reads: Vec<(usize, usize)>,
    given: Vec<Given>,
}

std::thread_local! {
    /// This is only there during a boot.
    static LOG: RefCell<Option<Log>> = const { RefCell::new(None) };
}

#[allow(dead_code)]
pub(crate) fn is_watched() -> bool {
    LOG.with_borrow(Option::is_some)
}

/// Note what the front end was given. All of the image has just been read, a page
/// at a time. This does not panic, as C can call it.
pub(crate) fn watch(contents: &[u8], matches: bool) {
    LOG.with_borrow_mut(|log| {
        if let Some(log) = log {
            let mut places = [0; PAGES];
            for (place, &(offset, len)) in places.iter_mut().rev().zip(log.reads.iter().rev()) {
                *place = if len == PAGE { offset } else { 0 };
            }
            log.given.push(Given {
                image: [OLD, NEW].into_iter().find(|&it| contents == image(it)),
                places,
                matches,
            });
        }
    });
}

/// Flash that notes where it is read, and can lose power.
struct Device {
    flash: TestFlash,
    /// How many more changes there are before it does.
    left: Option<u32>,
}

impl Device {
    fn check(&self) -> Result<(), Error> {
        if self.left == Some(0) {
            return Err(Error::PowerLoss);
        }
        Ok(())
    }

    /// Check before a change. The one that is interrupted does nothing.
    fn change(&mut self) -> Result<(), Error> {
        self.check()?;
        if let Some(left) = &mut self.left {
            *left -= 1;
        }
        self.check()
    }
}

impl Flash for Device {
    fn size(&self) -> u32 {
        self.flash.size()
    }

    fn erase_size(&self) -> u32 {
        self.flash.erase_size()
    }

    fn write_size(&self) -> u32 {
        self.flash.write_size()
    }

    fn erased_value(&self) -> Option<u8> {
        self.flash.erased_value()
    }

    fn has_ecc(&self) -> bool {
        self.flash.has_ecc()
    }

    fn can_read_erased(&self) -> bool {
        self.flash.can_read_erased()
    }

    fn read(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.read_unstable(offset, buf)
    }

    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.check()?;
        LOG.with_borrow_mut(|log| {
            if let Some(log) = log {
                log.reads.push((offset as usize, buf.len()));
            }
        });
        self.flash.read_unstable(offset, buf)
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Error> {
        self.change()?;
        self.flash.write(offset, data)
    }

    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Error> {
        self.change()?;
        self.flash.erase(offset, len)
    }
}

/// Every page of an image is different, and no two images share one.
fn image(first: u8) -> Vec<u8> {
    (0..PAGES * PAGE)
        .map(|index| first + (index / PAGE) as u8)
        .collect()
}

const OLD: u8 = 10;
const NEW: u8 = 20;

fn device() -> Device {
    let mut flash = TestFlash::new(PAGE as u32, 8);
    flash.data[PRIMARY_SLOT..][..PAGES * PAGE].copy_from_slice(&image(OLD));
    Device { flash, left: None }
}

/// The same, with the new image requested.
fn requested() -> Device {
    let mut device = device();
    device.flash.data[UPGRADE_SLOT..][..PAGES * PAGE].copy_from_slice(&image(NEW));
    request(&mut device, slots()).unwrap();
    device
}

/// Boot, and give the result and what the front end was given. This accepts only
/// these images.
fn boot_with(device: &mut Device, accepted: &[u8]) -> (Result<(), Error>, Vec<Given>) {
    let accepted: Vec<_> = (accepted.iter())
        .map(|&first| {
            let image = image(first);
            let mut hasher = DigestHasher::like(&Digest::Sha256([0; 32]));
            hasher.update(&image);
            (hasher.finish(), image.len() as u32)
        })
        .collect();
    LOG.set(Some(Log::default()));
    let result = run_boot(device, slots(), &accepted);
    (result, LOG.take().unwrap().given)
}

/// Where the pages are if they are in order, from page `first` of a slot.
fn places(slot: usize, first: usize) -> [usize; PAGES] {
    core::array::from_fn(|index| slot + (first + index) * PAGE)
}

fn given(first: u8, places: [usize; PAGES], matches: &[bool]) -> Vec<Given> {
    (matches.iter())
        .map(|&matches| Given {
            image: Some(first),
            places,
            matches,
        })
        .collect()
}

/// For each command, and for the end of the sequence: set the component, set the
/// parameters, match.
fn validated(first: u8) -> Vec<Given> {
    let matches = [false, false, false, true];
    given(first, places(PRIMARY_SLOT, 0), &matches)
}

/// The same, and then: set the component, invoke. There is no next one.
fn started(first: u8) -> Vec<Given> {
    let invoke = given(first, places(PRIMARY_SLOT, 0), &[true, true]);
    [validated(first), invoke].concat()
}

/// Set the component and its parameters, twice, match, set the component, swap.
/// The match is on the image to install. It does not count for the primary slot,
/// which is set for the swap. After that: match, and the end.
fn installed(first: u8, before: [usize; PAGES]) -> Vec<Given> {
    let matches = [false, false, false, false, false, true, false];
    [
        given(first, before, &matches),
        given(first, places(PRIMARY_SLOT, 0), &[false, true]),
    ]
    .concat()
}

/// Lose power at each change that a boot makes, boot again, and give what
/// happened in each of those second boots.
///
/// The first one puts image `first` in the primary slot, and then writes a mark.
/// If that was interrupted, it may count or not. If it does, the second boot has
/// something else to do, and has to give `after`. Those are left out.
fn resumed(
    device: impl Fn() -> Device,
    accepted: &[u8],
    first: u8,
    after: &[Given],
) -> Vec<Vec<Given>> {
    let end = given(first, places(PRIMARY_SLOT, 0), &[false, true]);
    let mut all = Vec::new();
    for changes in 1.. {
        let mut device = device();
        device.left = Some(changes);
        let (result, before) = boot_with(&mut device, accepted);
        if result != Err(Error::PowerLoss) {
            assert_eq!(result, Ok(()));
            break;
        }
        device.left = None;
        let (result, given) = boot_with(&mut device, accepted);
        assert_eq!(result, Ok(()), "{changes}");
        if !(before.ends_with(&end) && given == after) {
            all.push(given);
        }
    }
    all
}

/// Check a boot that went on with a swap. Before the swap, page `index` of the
/// image is either where it is at first, or already in the primary slot. The
/// result is how many are there.
fn check_resumed(all: &[Given], first: u8, at_first: [usize; PAGES]) -> usize {
    let at_last = places(PRIMARY_SLOT, 0);
    let before = all[0].places;
    for index in 0..PAGES {
        let place = before[index];
        let is_right = place == at_first[index] || place == at_last[index];
        assert!(is_right, "{before:?}");
    }
    assert_eq!(all, [installed(first, before), started(first)].concat());
    (0..PAGES).filter(|&i| before[i] == at_last[i]).count()
}

#[test]
fn an_ordinary_boot_gives_the_primary_slot() {
    let (result, given) = boot_with(&mut device(), &[OLD]);
    assert_eq!(result, Ok(()));
    assert_eq!(given, started(OLD));
}

#[test]
fn an_install_gives_the_new_image_until_it_is_in_the_primary_slot() {
    let (result, given) = boot_with(&mut requested(), &[OLD, NEW]);
    assert_eq!(result, Ok(()));
    // First is the old image, to see whether it can be kept.
    let expected = [
        validated(OLD),
        installed(NEW, places(UPGRADE_SLOT, 0)),
        started(NEW),
    ];
    assert_eq!(given, expected.concat());
}

#[test]
fn a_resumed_install_gives_the_new_image_wherever_its_pages_are() {
    let mut counts = [0; PAGES];
    // Once the new image is being tested, the next boot reverts it.
    let after = [installed(OLD, places(UPGRADE_SLOT, 1)), started(OLD)].concat();
    for given in resumed(requested, &[OLD, NEW], NEW, &after) {
        // Until the swap has started, this begins again.
        let given = given.strip_prefix(&validated(OLD)[..]).unwrap_or(&given);
        counts[check_resumed(given, NEW, places(UPGRADE_SLOT, 0))] += 1;
    }
    // It was interrupted with each number of pages in the primary slot. That is
    // never all of them, as nothing shows that the last copy is complete.
    assert!(counts.iter().all(|&count| count > 0), "{counts:?}");
}

/// A device that is testing the new image, which was not confirmed.
fn testing() -> Device {
    let mut device = requested();
    assert_eq!(boot_with(&mut device, &[OLD, NEW]).0, Ok(()));
    device
}

#[test]
fn a_revert_gives_the_old_image() {
    let (result, given) = boot_with(&mut testing(), &[OLD, NEW]);
    assert_eq!(result, Ok(()));
    // The swap put it one page after the start of the slot.
    let expected = [installed(OLD, places(UPGRADE_SLOT, 1)), started(OLD)];
    assert_eq!(given, expected.concat());

    let mut counts = [0; PAGES];
    for given in resumed(testing, &[OLD, NEW], OLD, &started(OLD)) {
        counts[check_resumed(&given, OLD, places(UPGRADE_SLOT, 1))] += 1;
    }
    assert!(counts.iter().all(|&count| count > 0), "{counts:?}");
}

/// The old image is not accepted, so it is not kept. The new one also stays in
/// the upgrade slot, but the primary slot is what counts after the copy.
#[test]
fn a_replace_gives_the_new_image_from_the_upgrade_slot_and_then_the_primary() {
    let expected = [installed(NEW, places(UPGRADE_SLOT, 0)), started(NEW)].concat();
    let (result, given) = boot_with(&mut requested(), &[NEW]);
    assert_eq!(result, Ok(()));
    assert_eq!(given, expected);

    let all = resumed(requested, &[NEW], NEW, &started(NEW));
    assert!(all.len() > PAGES);
    for given in all {
        assert_eq!(given, expected);
    }
}
