// SPDX-License-Identifier: Apache-2.0

//! What interrupted flash reads as, and what may be done with it.

use std::collections::HashSet;

use simflash::{Board, Point, Policy, SimFlash, Unstable};
use suitboot::flash::{Error, Flash};

use crate::common::{assert_violation, board, interrupt, paged, sectored};

const UNSTABLE_POINTS: [Point; 3] = [Point::Started, Point::Partial, Point::ApparentlyDone];
const OLD: u8 = 0x11;
const NEW: u8 = 0x22;

type Contents = Result<Vec<u8>, Error>;

/// What the first sector reads as on each of many boots after an erase of
/// it, or a write of `NEW` over all of it, was interrupted.
fn boots(seed: u64, mode: Unstable, ecc: bool, erase: bool, point: Point) -> Vec<Contents> {
    let board = Board::new(seed, mode, Policy::Panic);
    let mut flash = SimFlash::new(sectored().with_ecc(ecc), &board);
    if erase {
        flash.load(0, &[OLD; 64]);
        interrupt(&board, &mut flash, point, |f| f.erase(0, 64));
    } else {
        interrupt(&board, &mut flash, point, |f| f.write(0, &[NEW; 64]));
    }
    (0..50)
        .map(|_| {
            let contents = flash.inspect(0, 64);
            board.restart(None);
            contents
        })
        .collect()
}

#[test]
fn varying_data_can_become_anything() {
    for (ecc, erase) in [(false, false), (false, true), (true, false), (true, true)] {
        for point in UNSTABLE_POINTS {
            let seen = boots(1, Unstable::Varying, ecc, erase, point);
            let old: Contents = Ok(vec![if erase { OLD } else { 0xff }; 64]);
            let new: Contents = Ok(vec![if erase { 0xff } else { NEW }; 64]);
            match point {
                Point::Started => assert_eq!(seen[0], old),
                Point::ApparentlyDone => assert_eq!(seen[0], new),
                _ => assert!(seen[0] != old && seen[0] != new),
            }
            // Whatever it reads as at first, it may later appear not to have
            // happened, to have completed, or to be bad.
            let later = &seen[1..];
            assert!(later.contains(&old) && later.contains(&new));
            if ecc {
                assert!(later.contains(&Err(Error::Ecc)));
            } else {
                let good = [OLD, NEW, 0xff];
                assert!(
                    later
                        .iter()
                        .flatten()
                        .flatten()
                        .any(|byte| !good.contains(byte))
                );
            }
        }
    }
}

#[test]
fn held_data_stays_the_same() {
    for (ecc, erase) in [(false, false), (false, true), (true, false), (true, true)] {
        for point in UNSTABLE_POINTS {
            let seen = boots(1, Unstable::Held, ecc, erase, point);
            assert!(seen.iter().all(|contents| *contents == seen[0]));
        }
    }
}

#[test]
fn partial_data_is_a_mixture() {
    // Repeat the interruption with many seeds, to see everything it can do.
    let bytes: HashSet<u8> = (0..20)
        .flat_map(|seed| {
            let board = board(seed);
            let mut flash = SimFlash::new(sectored().with_erased_value(0), &board);
            flash.load(0, &[OLD; 64]);
            interrupt(&board, &mut flash, Point::Partial, |f| f.erase(0, 64));
            flash.inspect(0, 64).unwrap()
        })
        .collect();
    assert!(bytes.contains(&OLD) && bytes.contains(&0));
    assert!(bytes.len() > 20, "bad data should be arbitrary");
}

/// Records that share a sector do not all go at once.
#[test]
fn part_of_an_erase_can_be_intact() {
    let intact: HashSet<Vec<bool>> = (0..200)
        .map(|seed| {
            let board = board(seed);
            let mut flash = SimFlash::new(sectored(), &board);
            flash.load(0, &[OLD; 64]);
            interrupt(&board, &mut flash, Point::Partial, |f| f.erase(0, 64));
            let data = flash.inspect(0, 64).unwrap();
            data.chunks(8).map(|unit| unit == [OLD; 8]).collect()
        })
        .collect();
    // Either end can be damaged with the rest intact, and so can the middle.
    for hole in [0..1, 7..8, 3..5] {
        let expected: Vec<bool> = (0..8).map(|unit| !hole.contains(&unit)).collect();
        assert!(intact.contains(&expected), "{hole:?}");
    }
}

#[test]
fn ecc_fails_or_reads_whole_units() {
    let mut failed = 0;
    let mut good = HashSet::new();
    for seed in 0..50 {
        let board = board(seed);
        let mut flash = SimFlash::new(sectored().with_ecc(true), &board);
        interrupt(&board, &mut flash, Point::Partial, |f| {
            f.write(0, &[NEW; 8])
        });
        match flash.inspect(0, 8) {
            Ok(data) => {
                assert!(data == [NEW; 8] || data == [0xff; 8], "{data:?}");
                good.insert(data);
            }
            Err(error) => {
                assert_eq!(error, Error::Ecc);
                // The error is only for the unit that is bad.
                flash.read_unstable(8, &mut [0; 8]).unwrap();
                assert_eq!(flash.read_unstable(7, &mut [0; 2]), Err(Error::Ecc));
                failed += 1;
            }
        }
    }
    assert_eq!(good.len(), 2);
    assert!((10..40).contains(&failed), "{failed}");
}

#[test]
fn depends_only_on_the_seed() {
    let run = |seed| boots(seed, Unstable::Varying, false, true, Point::Partial);
    assert_eq!(run(1), run(1));
    assert_ne!(run(1), run(2));
}

#[test]
fn reads_consistently_in_any_order() {
    for ecc in [false, true] {
        let prepare = || {
            let board = board(3);
            let mut flash = SimFlash::new(sectored().with_ecc(ecc), &board);
            interrupt(&board, &mut flash, Point::Partial, |f| f.erase(0, 64));
            (board, flash)
        };
        let byte = |flash: &SimFlash, offset| {
            let mut buf = [0];
            flash.read_unstable(offset, &mut buf).map(|()| buf[0])
        };
        let (first_board, first) = prepare();
        let (second_board, second) = prepare();
        for _ in 0..10 {
            let forward: Vec<_> = (0..64).map(|offset| byte(&first, offset)).collect();
            let mut backward: Vec<_> = (0..64).rev().map(|offset| byte(&second, offset)).collect();
            backward.reverse();
            assert_eq!(forward, backward);
            let whole: Result<Vec<u8>, Error> = forward.into_iter().collect();
            assert_eq!(first.inspect(0, 64), whole);

            // Skipping the reads in a boot must not matter either.
            first_board.restart(None);
            first_board.restart(None);
            second_board.restart(None);
            let _ = second.inspect(0, 64);
            second_board.restart(None);
        }
    }
}

#[test]
fn held_data_is_released_when_the_upgrade_finishes() {
    let board = Board::new(1, Unstable::Held, Policy::Panic);
    let mut flash = SimFlash::new(sectored(), &board);
    interrupt(&board, &mut flash, Point::ApparentlyDone, |f| {
        f.write(0, &[NEW; 8])
    });

    // One upgrade finishes, and the next is interrupted in the same boot.
    // Only what was left by the first one is released.
    board.restart(Some(2));
    board.upgrade_finished();
    assert_eq!(flash.write(64, &[NEW; 8]), Err(Error::PowerLoss));
    // It must not change within the boot.
    assert_eq!(flash.inspect(0, 8), Ok(vec![NEW; 8]));

    let mut released = HashSet::new();
    for _ in 0..50 {
        board.restart(None);
        released.insert(flash.inspect(0, 8).unwrap());
        assert_eq!(flash.inspect(64, 8), Ok(vec![NEW; 8]));
    }
    assert!(released.len() > 2);
}

#[test]
fn an_interrupted_erase_starts_from_what_was_read() {
    // The page is unstable already when an erase of it barely starts. In the
    // held mode, that must not change what it reads as.
    for ecc in [false, true] {
        for seed in 0..20 {
            let board = Board::new(seed, Unstable::Held, Policy::Panic);
            let mut flash = SimFlash::new(sectored().with_ecc(ecc), &board);
            flash.load(0, &[OLD; 64]);
            interrupt(&board, &mut flash, Point::Partial, |f| f.erase(0, 64));
            let units = |flash: &SimFlash| -> Vec<Contents> {
                (0..8).map(|unit| flash.inspect(unit * 8, 8)).collect()
            };
            let before = units(&flash);
            interrupt(&board, &mut flash, Point::Started, |f| f.erase(0, 64));
            assert_eq!(units(&flash), before);
        }
    }
}

#[test]
fn rejects_normal_reads() {
    for point in UNSTABLE_POINTS {
        assert_violation(
            sectored(),
            move |board, flash| {
                interrupt(board, flash, point, |f| f.write(8, &[NEW; 8]));
            },
            // This only touches the last byte, and it may well be right.
            |flash| flash.read(15, &mut [0; 8]),
            "unstable",
        );
    }
    let board = board(1);
    let mut flash = SimFlash::new(sectored(), &board);
    interrupt(&board, &mut flash, Point::Started, |f| {
        f.write(8, &[NEW; 8])
    });
    flash.read(0, &mut [0; 8]).unwrap();
    flash.read(16, &mut [0; 8]).unwrap();
}

#[test]
fn repeating_a_write_makes_it_stable() {
    for point in UNSTABLE_POINTS {
        let board = board(1);
        let mut flash = SimFlash::new(sectored(), &board);
        interrupt(&board, &mut flash, point, |f| f.write(0, &[NEW; 24]));
        // It can be done in parts, and only those parts become stable.
        flash.write(8, &[NEW; 8]).unwrap();
        assert_eq!(flash.unstable_ranges(), [0..8, 16..24]);
        flash.write(0, &[NEW; 8]).unwrap();
        flash.write(16, &[NEW; 8]).unwrap();
        assert_eq!(flash.unstable_ranges(), []);
        for _ in 0..10 {
            board.restart(None);
            let mut buf = [0; 24];
            flash.read(0, &mut buf).unwrap();
            assert_eq!(buf, [NEW; 24]);
        }
    }
}

#[test]
fn rejects_a_bad_repeat_of_a_write() {
    for point in UNSTABLE_POINTS {
        // Even if it still reads as erased, the unit has been written.
        assert_violation(
            sectored(),
            move |board, flash| interrupt(board, flash, point, |f| f.write(0, &[NEW; 8])),
            |flash| flash.write(0, &[OLD; 8]),
            "different data",
        );
        assert_violation(
            paged(),
            move |board, flash| interrupt(board, flash, point, |f| f.write(0, &[NEW; 32])),
            |flash| flash.write(0, &[NEW; 32]),
            "cannot be written again",
        );
        // The interrupted write and its repeat use up the limit.
        assert_violation(
            sectored(),
            move |board, flash| {
                interrupt(board, flash, point, |f| f.write(0, &[NEW; 8]));
                flash.write(0, &[NEW; 8]).unwrap();
            },
            |flash| flash.write(0, &[NEW; 8]),
            "cannot be written again",
        );
    }
}

#[test]
fn an_interrupted_erase_must_be_repeated() {
    for point in UNSTABLE_POINTS {
        for params in [sectored(), paged()] {
            let erase_size = params.erase_size();
            let setup = move |board: &Board, flash: &mut SimFlash| {
                interrupt(board, flash, point, |f| f.erase(0, erase_size));
            };
            assert_violation(
                params.clone(),
                setup,
                |flash| flash.write(0, &vec![NEW; flash.write_size() as usize]),
                "its erase was interrupted",
            );

            let board = board(1);
            let mut flash = SimFlash::new(params, &board);
            setup(&board, &mut flash);
            assert_eq!(flash.unstable_ranges(), [0..erase_size]);
            flash.erase(0, erase_size).unwrap();
            assert_eq!(flash.unstable_ranges(), []);
            flash
                .write(0, &vec![NEW; flash.write_size() as usize])
                .unwrap();
        }
    }
    // Erasing after an interrupted write can be interrupted too, and then
    // the write may no longer be repeated.
    assert_violation(
        sectored(),
        |board, flash| {
            interrupt(board, flash, Point::Partial, |f| f.write(0, &[NEW; 8]));
            interrupt(board, flash, Point::Started, |f| f.erase(0, 64));
        },
        |flash| flash.write(0, &[NEW; 8]),
        "its erase was interrupted",
    );
}

#[test]
fn unstable_ranges_are_combined() {
    let board = board(1);
    let mut flash = SimFlash::new(sectored(), &board);
    interrupt(&board, &mut flash, Point::Partial, |f| {
        f.write(56, &[NEW; 8])
    });
    interrupt(&board, &mut flash, Point::Partial, |f| f.erase(64, 64));
    interrupt(&board, &mut flash, Point::Partial, |f| {
        f.write(8, &[NEW; 8])
    });
    assert_eq!(flash.unstable_ranges(), [8..16, 56..128]);
}
