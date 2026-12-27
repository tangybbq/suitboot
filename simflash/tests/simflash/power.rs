// SPDX-License-Identifier: Apache-2.0

//! Where power is lost, and what may be done after it.

use simflash::{Board, Point, SimFlash};
use suitboot::flash::{Error, Flash};

use crate::common::{assert_violation, board, interrupt, paged, sectored};

const POINTS: [Point; 4] = [
    Point::Started,
    Point::Partial,
    Point::ApparentlyDone,
    Point::Finished,
];

/// Two erases and two writes, with reads that must not count.
fn sequence(flash: &mut dyn Flash) -> Result<(), Error> {
    let mut buf = [0; 16];
    flash.erase(0, 64)?;
    flash.write(0, &[1; 16])?;
    flash.read(0, &mut buf)?;
    flash.erase(64, 64)?;
    flash.read_unstable(0, &mut buf)?;
    flash.write(64, &[2; 8])
}

#[test]
fn hits_every_point_once() {
    let run = |limit| {
        let board = board(1);
        let mut flash = SimFlash::new(sectored(), &board);
        flash.load(0, &[9; 128]);
        board.restart(limit);
        let result = sequence(&mut flash);
        (board, flash, result)
    };

    let (board, _, result) = run(None);
    assert_eq!(result, Ok(()));
    let total = board.points();
    assert_eq!(total, 16);

    // The range that each operation covers, to tell which was interrupted.
    let ranges = [0..64, 0..16, 64..128, 64..72];
    for limit in 0..total {
        let (board, flash, result) = run(Some(limit));
        assert_eq!(result, Err(Error::PowerLoss));
        let point = POINTS[limit as usize % 4];
        assert_eq!(board.power_lost(), Some(point));
        assert_eq!(board.points(), limit + 1);

        let range = ranges[limit as usize / 4].clone();
        let unstable = flash.unstable_ranges();
        if point == Point::Finished {
            assert_eq!(unstable, []);
        } else {
            assert_eq!(unstable, [range]);
        }
    }

    // A limit equal to the total lets it complete.
    let (board, _, result) = run(Some(total));
    assert_eq!(result, Ok(()));
    assert_eq!(board.power_lost(), None);
}

#[test]
fn points_have_the_right_contents() {
    for point in POINTS {
        let board = board(1);
        let mut flash = SimFlash::new(sectored(), &board);
        interrupt(&board, &mut flash, point, |f| f.write(8, &[1; 16]));
        let data = flash.inspect(0, 32).unwrap();
        match point {
            Point::Started => assert_eq!(data[8..24], [0xff; 16]),
            Point::Partial => assert!(data[8..24] != [0xff; 16] && data[8..24] != [1; 16]),
            _ => assert_eq!(data[8..24], [1; 16]),
        }
        // The neighbors are never affected.
        assert_eq!(data[..8], [0xff; 8]);
        assert_eq!(data[24..], [0xff; 8]);

        flash.load(0, &[1; 64]);
        interrupt(&board, &mut flash, point, |f| f.erase(0, 64));
        let data = flash.inspect(0, 64).unwrap();
        match point {
            Point::Started => assert_eq!(data, [1; 64]),
            Point::Partial => assert!(data != [0xff; 64] && data != [1; 64]),
            _ => assert_eq!(data, [0xff; 64]),
        }
    }
}

#[test]
fn finished_operations_need_no_repair() {
    let board = board(1);
    let mut flash = SimFlash::new(paged(), &board);
    interrupt(&board, &mut flash, Point::Finished, |f| {
        f.write(0, &[1; 32])
    });
    flash.read(0, &mut [0; 32]).unwrap();
    interrupt(&board, &mut flash, Point::Finished, |f| f.erase(0, 32));
    flash.write(0, &[2; 32]).unwrap();
    assert_eq!(flash.inspect(0, 32), Ok(vec![2; 32]));
}

#[test]
fn restart_keeps_contents_and_sets_a_new_limit() {
    let board = board(1);
    let mut flash = SimFlash::new(sectored(), &board);
    flash.write(0, &[1; 8]).unwrap();
    board.restart(Some(4));
    assert_eq!(board.points(), 0);
    flash.write(8, &[2; 8]).unwrap();
    assert_eq!(flash.write(16, &[3; 8]), Err(Error::PowerLoss));

    // Recovery can be interrupted as well.
    board.restart(Some(1));
    assert_eq!(board.power_lost(), None);
    assert_eq!(flash.erase(64, 64), Err(Error::PowerLoss));
    assert_eq!(board.power_lost(), Some(Point::Partial));

    board.restart(None);
    let mut buf = [0; 16];
    flash.read(0, &mut buf).unwrap();
    assert_eq!(buf[..8], [1; 8]);
    assert_eq!(buf[8..], [2; 8]);
    assert_eq!(flash.unstable_ranges(), [16..24, 64..128]);
}

#[test]
fn rejects_operations_after_a_loss() {
    let check = |call: fn(&mut dyn Flash) -> _| {
        // Even if the last operation finished, the code must have stopped.
        for limit in 0..4 {
            assert_violation(
                sectored(),
                move |board, flash| {
                    board.restart(Some(limit));
                    flash.write(0, &[1; 8]).unwrap_err();
                },
                call,
                "after power was lost",
            );
        }
    };
    check(|flash| flash.read(64, &mut [0; 8]));
    check(|flash| flash.read_unstable(64, &mut [0; 8]));
    check(|flash| flash.write(64, &[1; 8]));
    check(|flash| flash.erase(64, 64));
}

/// Run a write that is itself the last allowed rewrite.
fn last_rewrite(limit: Option<u64>) -> (Board, SimFlash, Result<(), Error>) {
    let board = board(1);
    let mut flash = SimFlash::new(sectored(), &board);
    flash.write(8, &[1; 8]).unwrap();
    board.restart(limit);
    // Only the second of these units is being written again.
    let result = flash
        .write(0, &[1; 16])
        .and_then(|()| flash.write(16, &[1; 8]));
    (board, flash, result)
}

#[test]
fn does_not_interrupt_the_last_rewrite() {
    assert_eq!(last_rewrite(None).0.points(), 8);
    for limit in 0..8 {
        let (board, mut flash, result) = last_rewrite(Some(limit));
        assert_eq!(result, Err(Error::PowerLoss));
        if limit < 4 {
            assert_eq!(board.power_lost(), Some(Point::Finished));
            assert_eq!(board.points(), 4);
            assert_eq!(flash.unstable_ranges(), []);
            assert_eq!(flash.inspect(0, 24).unwrap()[..16], [1; 16]);
        } else {
            // Later points keep their numbers.
            assert_eq!(board.power_lost(), Some(POINTS[limit as usize - 4]));
            assert_eq!(board.points(), limit + 1);
        }
        // A loss that was at the finished point anyway is not adjusted.
        assert_eq!(board.adjusted_losses(), u64::from(limit < 3));

        // An erase can always be repeated, so it is not protected.
        interrupt(&board, &mut flash, Point::Partial, |f| f.erase(0, 64));
    }
}

#[test]
fn interrupts_rewrites_while_more_are_left() {
    let board = board(1);
    let mut flash = SimFlash::new(sectored().with_rewrite_limit(2), &board);
    for _ in 0..2 {
        interrupt(&board, &mut flash, Point::Partial, |f| f.write(0, &[1; 8]));
        assert_eq!(flash.unstable_ranges(), [0..8]);
    }
    // Interrupted writes count, so this is the last one.
    board.restart(Some(1));
    assert_eq!(flash.write(0, &[1; 8]), Err(Error::PowerLoss));
    assert_eq!(board.power_lost(), Some(Point::Finished));
    assert_eq!(board.adjusted_losses(), 1);
    assert_eq!(flash.unstable_ranges(), []);
}

#[test]
fn interrupts_first_writes_whatever_the_limit() {
    for limit in 0..3 {
        let board = board(1);
        let mut flash = SimFlash::new(sectored().with_rewrite_limit(limit), &board);
        interrupt(&board, &mut flash, Point::Started, |f| f.write(0, &[1; 8]));
        assert_eq!(flash.unstable_ranges(), [0..8]);
        assert_eq!(board.adjusted_losses(), 0);
    }
}

/// Where the code can do without another write, the last rewrite is interrupted as
/// any other write is. The one after that is not a violation, and does not work.
#[test]
fn interrupts_the_last_rewrite_where_nothing_depends_on_it() {
    for (seed, is_noticed) in [(2, true), (3, false)] {
        let board = board(seed);
        let mut flash = SimFlash::new(sectored(), &board);
        flash.set_expendable(0..16);
        flash.write(0, &[1; 16]).unwrap();
        interrupt(&board, &mut flash, Point::Partial, |f| f.write(0, &[1; 8]));
        assert_eq!(flash.unstable_ranges(), [0..8]);
        assert_eq!(flash.exhausted(), 0);

        board.restart(None);
        let result = flash.write(0, &[1; 8]);
        assert_eq!(result.is_err(), is_noticed);
        assert_eq!(flash.exhausted(), 1);
        if !is_noticed {
            assert_ne!(flash.inspect(0, 8).unwrap(), [1; 8]);
        }
        // Nor is it one the next time.
        let result = flash.write(0, &[1; 8]);
        assert_eq!(result.is_err(), is_noticed);
        assert_eq!(flash.exhausted(), 2);
        assert_eq!(board.first_violation(), None);

        // An erase makes it usable again.
        flash.erase(0, 64).unwrap();
        flash.write(0, &[2; 8]).unwrap();
        assert_eq!(flash.exhausted(), 2);
    }
}

/// Bad ECC is stable, so it is not a violation to read it. An erase repairs it.
#[test]
fn damage_lasts_until_an_erase() {
    let board = board(0);
    let mut flash = SimFlash::new(sectored().with_ecc(true), &board);
    flash.write(0, &[1; 16]).unwrap();
    flash.damage(8);
    for _ in 0..2 {
        assert_eq!(flash.read(0, &mut [0; 8]), Ok(()));
        assert_eq!(flash.read(0, &mut [0; 16]), Err(Error::Ecc));
        assert_eq!(flash.inspect(8, 8), Err(Error::Ecc));
        assert_eq!(flash.unstable_ranges(), []);
        board.restart(None);
    }
    flash.erase(0, 64).unwrap();
    flash.write(8, &[1; 8]).unwrap();
    assert_eq!(flash.inspect(8, 8).unwrap(), [1; 8]);
    assert_eq!(board.first_violation(), None);
}
