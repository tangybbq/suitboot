// SPDX-License-Identifier: Apache-2.0

//! Memory that needs no erase.

use std::collections::HashSet;

use simflash::{Board, Params, ParamsError, Point, Policy, SimFlash, Unstable};
use suitboot::flash::{Error, Flash};

use crate::common::{assert_violation, board, interrupt};

const OLD: u8 = 0x11;
const NEW: u8 = 0x22;
const UNSTABLE_POINTS: [Point; 3] = [Point::Started, Point::Partial, Point::ApparentlyDone];

/// Two pages of 64 bytes, with write units of 8.
fn params() -> Params {
    Params::without_erase(128, 64, 8).unwrap()
}

#[test]
fn has_no_erase_parameters() {
    assert_eq!(params().erased_value(), None);
    assert_eq!(params().rewrite_limit(), None);
    assert_eq!(params().erase_size(), 64);
    let flash = SimFlash::new(params().with_ecc(true), &board(1));
    assert_eq!(flash.erased_value(), None);
    assert!(flash.has_ecc());
    // The geometry is checked as for any other device.
    assert_eq!(Params::without_erase(100, 64, 8), Err(ParamsError::Size));
}

#[test]
#[should_panic(expected = "cannot have an erased value")]
fn rejects_an_erased_value() {
    let _ = params().with_erased_value(0);
}

#[test]
#[should_panic(expected = "cannot have a rewrite limit")]
fn rejects_a_rewrite_limit() {
    let _ = params().with_rewrite_limit(1);
}

#[test]
fn starts_with_arbitrary_contents() {
    let contents = |board: &Board| SimFlash::new(params(), board).inspect(0, 128).unwrap();
    let first = board(1);
    let data = contents(&first);
    let distinct: HashSet<_> = data.iter().collect();
    assert!(distinct.len() > 32, "{data:x?}");
    // They come from the seed, and differ for each device.
    assert_ne!(contents(&first), data);
    assert_eq!(contents(&board(1)), data);
    assert_ne!(contents(&board(2)), data);
    // They are stable.
    let flash = SimFlash::new(params(), &board(1));
    assert_eq!(flash.unstable_ranges(), []);
    flash.read(0, &mut [0; 128]).unwrap();
}

#[test]
fn writes_replace_anything() {
    let board = board(1);
    let mut flash = SimFlash::new(params(), &board);
    for value in 0..20 {
        flash.write(0, &[value; 16]).unwrap();
        flash.write(8, &[value; 8]).unwrap();
        assert_eq!(flash.inspect(0, 16), Ok(vec![value; 16]));
    }
}

#[test]
fn loaded_data_can_be_replaced() {
    let mut flash = SimFlash::new(params(), &board(1));
    flash.load(0, &[0xff; 64]);
    assert_eq!(flash.inspect(0, 64), Ok(vec![0xff; 64]));
    flash.write(0, &[NEW; 64]).unwrap();
    flash.load(0, &[OLD; 64]);
    flash.write(0, &[NEW; 64]).unwrap();
    assert_eq!(flash.inspect(0, 64), Ok(vec![NEW; 64]));
}

#[test]
fn erase_does_nothing() {
    let board = board(1);
    let mut flash = SimFlash::new(params(), &board);
    flash.load(0, &[OLD; 128]);
    // It cannot be interrupted either.
    board.restart(Some(0));
    flash.erase(0, 128).unwrap();
    assert_eq!(board.points(), 0);
    assert_eq!(board.power_lost(), None);
    assert_eq!(flash.inspect(0, 128), Ok(vec![OLD; 128]));
}

#[test]
fn erase_is_still_checked() {
    let check = |call: fn(&mut dyn Flash) -> _, expected| {
        assert_violation(params(), |_, _| (), call, expected);
    };
    check(|flash| flash.erase(8, 64), "not aligned to 64");
    check(|flash| flash.erase(0, 72), "not aligned to 64");
    check(|flash| flash.erase(64, 128), "out of bounds");
    // So are writes.
    check(|flash| flash.write(4, &[0; 8]), "not aligned to 8");
    check(|flash| flash.write(120, &[0; 16]), "out of bounds");
    assert_violation(
        params(),
        |board, flash| {
            board.restart(Some(0));
            flash.write(0, &[NEW; 8]).unwrap_err();
        },
        |flash| flash.erase(0, 64),
        "after power was lost",
    );
}

#[test]
fn only_a_write_makes_it_stable() {
    for point in UNSTABLE_POINTS {
        // The same data, or different data.
        for value in [NEW, OLD, 0xff] {
            let board = board(1);
            let mut flash = SimFlash::new(params(), &board);
            interrupt(&board, &mut flash, point, |f| f.write(0, &[NEW; 16]));
            let before = flash.inspect(0, 16);
            flash.erase(0, 64).unwrap();
            assert_eq!(flash.unstable_ranges(), [0..16]);
            assert_eq!(flash.inspect(0, 16), before);

            flash.write(0, &[value; 8]).unwrap();
            assert_eq!(flash.unstable_ranges(), [8..16]);
            flash.write(8, &[value; 8]).unwrap();
            assert_eq!(flash.unstable_ranges(), []);
            for _ in 0..10 {
                board.restart(None);
                let mut buf = [0; 16];
                flash.read(0, &mut buf).unwrap();
                assert_eq!(buf, [value; 16]);
            }
        }
    }
    assert_violation(
        params(),
        |board, flash| {
            interrupt(board, flash, Point::ApparentlyDone, |f| {
                f.write(0, &[NEW; 8])
            });
            flash.erase(0, 64).unwrap();
        },
        |flash| flash.read(0, &mut [0; 8]),
        "unstable",
    );
}

#[test]
fn writes_can_always_be_interrupted() {
    let board = board(1);
    let mut flash = SimFlash::new(params(), &board);
    for _ in 0..10 {
        for point in UNSTABLE_POINTS {
            interrupt(&board, &mut flash, point, |f| f.write(0, &[NEW; 8]));
            assert_eq!(flash.unstable_ranges(), [0..8]);
        }
    }
    interrupt(&board, &mut flash, Point::Finished, |f| {
        f.write(0, &[NEW; 8])
    });
    assert_eq!(flash.unstable_ranges(), []);
    assert_eq!(board.adjusted_losses(), 0);
}

#[test]
fn interrupted_writes_are_never_erased() {
    // Without ECC, every value is equally likely in the bad bytes, so there
    // is none that stands out. With ECC, whole units are old, new, or bad.
    let mut counts = [0; 256];
    let mut failed = 0;
    for ecc in [false, true] {
        for seed in 0..50 {
            let board = Board::new(seed, Unstable::Varying, Policy::Panic);
            let mut flash = SimFlash::new(params().with_ecc(ecc), &board);
            flash.load(0, &[OLD; 64]);
            interrupt(&board, &mut flash, Point::Partial, |f| {
                f.write(0, &[NEW; 64])
            });
            for _ in 0..10 {
                for offset in (0..64).step_by(8) {
                    match flash.inspect(offset, 8) {
                        Ok(unit) if ecc => {
                            assert!(unit == [OLD; 8] || unit == [NEW; 8], "{unit:x?}");
                        }
                        Ok(unit) => unit.iter().for_each(|&byte| counts[byte as usize] += 1),
                        Err(error) => {
                            assert!(ecc);
                            assert_eq!(error, Error::Ecc);
                            failed += 1;
                        }
                    }
                }
                board.restart(None);
            }
        }
    }
    assert!(failed > 0);
    let (old, new) = (counts[OLD as usize], counts[NEW as usize]);
    counts[OLD as usize] = 0;
    counts[NEW as usize] = 0;
    let most = *counts.iter().max().unwrap();
    assert!(most > 0 && old > 10 * most && new > 10 * most, "{counts:?}");
    assert!(most < 4 * (counts.iter().sum::<u32>() / 254), "{counts:?}");
}

#[test]
fn interrupted_writes_become_anything() {
    let board = board(1);
    let mut flash = SimFlash::new(params(), &board);
    flash.load(0, &[OLD; 64]);
    interrupt(&board, &mut flash, Point::Started, |f| {
        f.write(0, &[NEW; 64])
    });
    assert_eq!(flash.inspect(0, 64), Ok(vec![OLD; 64]));
    let seen: HashSet<_> = (0..50)
        .map(|_| {
            board.restart(None);
            flash.inspect(0, 64).unwrap()
        })
        .collect();
    assert!(seen.contains(&vec![OLD; 64]) && seen.contains(&vec![NEW; 64]));
    assert!(seen.len() > 2);
}
