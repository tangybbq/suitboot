// SPDX-License-Identifier: Apache-2.0

//! The check for erased flash, and devices where erased flash cannot be read.

use std::collections::HashSet;

use simflash::{Board, Params, Point, Policy, SimFlash, Unstable};
use suitboot::flash::{Error, Flash};

use crate::common::{RECORD, assert_violation, board, interrupt, paged, sectored};

const UNSTABLE_POINTS: [Point; 3] = [Point::Started, Point::Partial, Point::ApparentlyDone];
const OLD: u8 = 0x11;
const NEW: u8 = 0x22;

fn unreadable() -> Params {
    sectored().with_unreadable_erased()
}

#[test]
fn only_a_device_with_ecc_can_have_it() {
    for params in [sectored(), paged(), sectored().with_ecc(true)] {
        assert!(params.can_read_erased());
        assert!(SimFlash::new(params, &board(1)).can_read_erased());
    }
    let params = unreadable();
    assert!(params.has_ecc() && !params.can_read_erased());
    let flash = SimFlash::new(params.with_ecc(true).with_erased_value(0), &board(1));
    assert!(flash.has_ecc() && !flash.can_read_erased());
    assert_eq!(flash.erased_value(), Some(0));

    let no_erase = Params::without_erase(128, 64, 8).unwrap();
    assert!(no_erase.can_read_erased());
}

#[test]
#[should_panic(expected = "only a device with ECC")]
fn the_ecc_cannot_be_taken_away() {
    let _ = unreadable().with_ecc(false);
}

#[test]
#[should_panic(expected = "cannot have erased flash")]
fn rejects_a_device_that_needs_no_erase() {
    let _ = Params::without_erase(128, 64, 8)
        .unwrap()
        .with_unreadable_erased();
}

/// What was written can be read, even if it is the erased value. A read fails if
/// any of it is erased.
#[test]
fn tells_erased_from_written() {
    for erased in [0, 0xff] {
        let board = board(1);
        let mut flash = SimFlash::new(unreadable().with_erased_value(erased), &board);
        assert_eq!(flash.looks_erased(0, 128), Ok(true));
        flash.write(8, &[erased; 8]).unwrap();
        flash.write(16, &[NEW; 8]).unwrap();
        for (offset, len, expected) in [
            (8, 16, Ok(())),
            (11, 5, Ok(())),
            (0, 1, Err(Error::Ecc)),
            (7, 2, Err(Error::Ecc)),
            (23, 2, Err(Error::Ecc)),
            (0, 128, Err(Error::Ecc)),
        ] {
            let buf = &mut vec![0; len];
            assert_eq!(flash.read(offset, buf), expected, "{offset}, {len}");
            assert_eq!(flash.read_unstable(offset, buf), expected);
            assert_eq!(flash.inspect(offset, len as u32).map(|_| ()), expected);
        }
        assert_eq!(flash.inspect(8, 8), Ok(vec![erased; 8]));
        for (offset, len, expected) in [
            (0, 8, true),
            (8, 8, false),
            (0, 16, false),
            (16, 8, false),
            (24, 104, true),
        ] {
            assert_eq!(flash.looks_erased(offset, len), Ok(expected), "{offset}");
            assert_eq!(flash.inspect_erased(offset, len), expected);
        }
        flash.erase(0, 64).unwrap();
        assert_eq!(flash.looks_erased(0, 64), Ok(true));
        assert_eq!(flash.read(8, &mut [0; 8]), Err(Error::Ecc));
        assert_eq!(board.first_violation(), None);
    }
}

/// Where erased flash can be read, the check only compares.
#[test]
fn compares_what_can_be_read() {
    for ecc in [false, true] {
        let mut flash = SimFlash::new(sectored().with_ecc(ecc), &board(1));
        flash.write(8, &[0xff; 8]).unwrap();
        flash.write(16, &[NEW; 8]).unwrap();
        assert_eq!(flash.looks_erased(0, 16), Ok(true));
        assert_eq!(flash.looks_erased(8, 16), Ok(false));
        if ecc {
            flash.damage(0);
            assert_eq!(flash.looks_erased(0, 8), Ok(false));
        }
    }
    for (ecc, erase, seed) in [false, true]
        .into_iter()
        .flat_map(|ecc| [false, true].map(|erase| (ecc, erase)))
        .flat_map(|(ecc, erase)| (0..20).map(move |seed| (ecc, erase, seed)))
    {
        let board = board(seed);
        let mut flash = SimFlash::new(sectored().with_ecc(ecc), &board);
        lose_partly(&board, &mut flash, erase, Point::Partial);
        for _ in 0..5 {
            for offset in (0..64).step_by(8) {
                let is_blank = flash.inspect(offset, 8) == Ok(vec![0xff; 8]);
                assert_eq!(flash.looks_erased(offset, 8), Ok(is_blank));
            }
            board.restart(None);
        }
    }
}

#[test]
fn rejects_what_is_not_a_whole_range() {
    for params in [sectored(), unreadable()] {
        let check = |call: fn(&mut dyn Flash) -> _, expected| {
            assert_violation(params.clone(), |_, _| (), call, expected);
        };
        check(|flash| flash.looks_erased(4, 8).map(|_| ()), "not aligned");
        check(|flash| flash.looks_erased(0, 12).map(|_| ()), "not aligned");
        check(
            |flash| flash.looks_erased(120, 16).map(|_| ()),
            "out of bounds",
        );
        check(|flash| flash.looks_erased(0, 0).map(|_| ()), "it is empty");
    }
    assert_violation(
        Params::without_erase(128, 64, 8).unwrap(),
        |_, _| (),
        |flash| flash.looks_erased(0, 8).map(|_| ()),
        "needs no erase",
    );
    let board = Board::new(1, Unstable::Varying, RECORD);
    let mut flash = SimFlash::new(unreadable(), &board);
    board.restart(Some(0));
    flash.erase(0, 64).unwrap_err();
    assert_eq!(flash.looks_erased(0, 8), Err(Error::PowerLoss));
    assert!(board.first_violation().unwrap().contains("after power"));
}

/// Interrupt an erase of the first sector, or a write of all of it.
fn lose_partly(board: &Board, flash: &mut SimFlash, erase: bool, point: Point) {
    if erase {
        flash.load(0, &[OLD; 64]);
        interrupt(board, flash, point, |f| f.erase(0, 64));
    } else {
        interrupt(board, flash, point, |f| f.write(0, &[NEW; 64]));
    }
}

/// What one unit can look like in one boot: what it reads as, or `None` if it
/// cannot be read, and whether it looks erased.
type Look = (Option<u8>, bool);

fn looks(flash: &SimFlash) -> Vec<Look> {
    (0..64)
        .step_by(8)
        .map(|offset| {
            let mut data = [0; 8];
            let read = flash.read_unstable(offset, &mut data);
            assert!(matches!(read, Ok(()) | Err(Error::Ecc)));
            assert!(data.iter().all(|&byte| byte == data[0]));
            // The same again, as nothing changes within a boot.
            let erased = flash.looks_erased(offset, 8).unwrap();
            assert_eq!(flash.looks_erased(offset, 8), Ok(erased));
            (read.is_ok().then_some(data[0]), erased)
        })
        .collect()
}

/// Wherever an operation is interrupted, the check can give either answer for
/// whatever a read gives, and both can change with the next boot. The whole range
/// can look erased, or none of it, or some.
#[test]
fn an_interruption_can_look_like_anything() {
    for (erase, point) in [false, true]
        .into_iter()
        .flat_map(|erase| UNSTABLE_POINTS.map(|point| (erase, point)))
    {
        let (mut first, mut later) = (HashSet::new(), HashSet::new());
        let (mut counts, mut changes) = (HashSet::new(), HashSet::new());
        for seed in 0..60 {
            let board = board(seed);
            let mut flash = SimFlash::new(unreadable(), &board);
            lose_partly(&board, &mut flash, erase, point);
            let mut before = looks(&flash);
            first.extend(before.iter().copied());
            for _ in 0..20 {
                counts.insert(before.iter().filter(|look| look.1).count());
                board.restart(None);
                let after = looks(&flash);
                later.extend(after.iter().copied());
                // The check can change even if the read does not.
                let same = before.iter().zip(&after).filter(|(a, b)| a.0 == b.0);
                changes.extend(same.map(|(a, b)| (a.1, b.1)));
                before = after;
            }
        }
        let data = if erase { OLD } else { NEW };
        let all: HashSet<Look> = [Some(data), Some(0xff), None]
            .into_iter()
            .flat_map(|read| [(read, false), (read, true)])
            .collect();
        assert_eq!(later, all, "{erase}, {point:?}");
        // What it was before, or what it is to be, is there at first.
        let expected = match (point, erase) {
            (Point::Started, true) | (Point::ApparentlyDone, false) => Some(data),
            _ => None,
        };
        for erased in [false, true] {
            assert!(first.contains(&(expected, erased)), "{erase}, {point:?}");
        }
        if point != Point::Partial {
            assert_eq!(first.len(), 2, "{erase}, {point:?}: {first:?}");
        }
        assert!(counts.contains(&0) && counts.contains(&8) && counts.len() > 4);
        assert_eq!(changes.len(), 4);
    }
}

/// What the first boot finds is kept, until the upgrade finishes.
#[test]
fn the_check_is_held_as_well() {
    let mut changed = 0;
    for (seed, erase) in (0..20).flat_map(|seed| [(seed, false), (seed, true)]) {
        let board = Board::new(seed, Unstable::Held, Policy::Panic);
        let mut flash = SimFlash::new(unreadable(), &board);
        lose_partly(&board, &mut flash, erase, Point::Partial);
        let before = looks(&flash);
        for _ in 0..10 {
            board.restart(None);
            assert_eq!(looks(&flash), before);
        }
        board.upgrade_finished();
        board.restart(None);
        changed += usize::from(looks(&flash) != before);
    }
    assert!(changed > 20);
}

/// Once an operation completes, nothing is left of the one that was interrupted.
#[test]
fn a_complete_operation_can_be_relied_on() {
    for (seed, point) in (0..10).flat_map(|seed| UNSTABLE_POINTS.map(|point| (seed, point))) {
        let board = board(seed);
        let mut flash = SimFlash::new(unreadable(), &board);
        interrupt(&board, &mut flash, point, |f| f.write(0, &[0xff; 8]));
        flash.write(0, &[0xff; 8]).unwrap();
        interrupt(&board, &mut flash, point, |f| f.erase(64, 64));
        flash.erase(64, 64).unwrap();
        for _ in 0..5 {
            board.restart(None);
            flash.read(0, &mut [0; 8]).unwrap();
            assert_eq!(flash.looks_erased(0, 8), Ok(false));
            assert_eq!(flash.read(64, &mut [0; 8]), Err(Error::Ecc));
            assert_eq!(flash.looks_erased(64, 64), Ok(true));
        }
    }
}

/// An image that is loaded can be read, even where it is blank.
#[test]
fn load_writes_blank_units() {
    let mut flash = SimFlash::new(unreadable(), &board(1));
    flash.load(0, &[0xff; 64]);
    flash.read(0, &mut [0; 64]).unwrap();
    assert_eq!(flash.looks_erased(0, 8), Ok(false));
    flash.load_erased(8, 16);
    assert_eq!(flash.looks_erased(8, 16), Ok(true));
    assert_eq!(flash.read(8, &mut [0; 8]), Err(Error::Ecc));
    flash.read(24, &mut [0; 40]).unwrap();
    flash.write(8, &[NEW; 8]).unwrap();
}

/// Bad ECC in any range, which does not look erased, whatever was there.
#[test]
fn any_range_can_be_damaged() {
    for params in [unreadable(), sectored().with_ecc(true)] {
        let board = board(1);
        let mut flash = SimFlash::new(params, &board);
        flash.write(8, &[NEW; 16]).unwrap();
        flash.damage_range(16, 24);
        for _ in 0..3 {
            for offset in [16, 24, 32] {
                assert_eq!(flash.read(offset, &mut [0; 1]), Err(Error::Ecc));
                assert_eq!(flash.looks_erased(offset, 8), Ok(false));
            }
            flash.read(8, &mut [0; 8]).unwrap();
            assert_eq!(flash.looks_erased(40, 88), Ok(true));
            assert_eq!(flash.unstable_ranges(), []);
            board.restart(None);
        }
        flash.erase(0, 64).unwrap();
        assert_eq!(flash.looks_erased(0, 64), Ok(true));
    }
}
