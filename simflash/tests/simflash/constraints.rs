// SPDX-License-Identifier: Apache-2.0

//! Normal operation, and the violations that do not involve a power loss.

use simflash::{Point, SimFlash};
use suitboot::flash::Flash;

use crate::common::{assert_violation, board, interrupt, paged, sectored};

#[test]
fn erase_write_and_read() {
    let mut flash = SimFlash::new(sectored().with_erased_value(0xa5), &board(1));
    assert_eq!(flash.inspect(0, 128), Ok(vec![0xa5; 128]));

    flash.write(56, &[1; 16]).unwrap();
    // Reads need no alignment, and may cross units and sectors.
    let mut buf = [0; 20];
    flash.read(55, &mut buf).unwrap();
    assert_eq!(buf[0], 0xa5);
    assert_eq!(buf[1..17], [1; 16]);
    assert_eq!(buf[17..], [0xa5; 3]);
    let mut again = [0; 20];
    flash.read_unstable(55, &mut again).unwrap();
    assert_eq!(again, buf);

    // Only the sector that is erased changes.
    flash.erase(0, 64).unwrap();
    assert_eq!(flash.inspect(56, 8), Ok(vec![0xa5; 8]));
    assert_eq!(flash.inspect(64, 8), Ok(vec![1; 8]));
}

#[test]
fn reaches_the_end_of_the_device() {
    let mut flash = SimFlash::new(sectored(), &board(1));
    flash.write(120, &[1; 8]).unwrap();
    flash.read(127, &mut [0; 1]).unwrap();
    flash.erase(0, 128).unwrap();
}

#[test]
fn empty_operations_do_nothing() {
    let board = board(1);
    let mut flash = SimFlash::new(sectored(), &board);
    board.restart(Some(0));
    flash.write(128, &[]).unwrap();
    flash.erase(128, 0).unwrap();
    flash.read(128, &mut []).unwrap();
    assert_eq!(board.points(), 0);
}

#[test]
fn rejects_misalignment() {
    let check = |call: fn(&mut dyn Flash) -> _| {
        assert_violation(sectored(), |_, _| (), call, "not aligned");
    };
    check(|flash| flash.write(4, &[0; 8]));
    check(|flash| flash.write(0, &[0; 12]));
    check(|flash| flash.erase(8, 64));
    check(|flash| flash.erase(0, 72));
}

#[test]
fn rejects_out_of_bounds() {
    let check = |call: fn(&mut dyn Flash) -> _| {
        assert_violation(sectored(), |_, _| (), call, "out of bounds");
    };
    check(|flash| flash.write(120, &[0; 16]));
    check(|flash| flash.write(128, &[0; 8]));
    check(|flash| flash.erase(64, 128));
    check(|flash| flash.read(121, &mut [0; 8]));
    check(|flash| flash.read_unstable(121, &mut [0; 8]));
    // The end of the range does not fit in 32 bits.
    check(|flash| flash.erase(0xffff_ffc0, 64));
    check(|flash| flash.read(0xffff_ffff, &mut [0; 8]));
}

#[test]
fn rejects_different_data() {
    assert_violation(
        sectored(),
        |_, flash| flash.write(0, &[0x0f; 8]).unwrap(),
        // Real flash could clear these bits, but this is still not allowed.
        |flash| flash.write(0, &[0x0e; 8]),
        "different data",
    );
    // Only the last unit of the write is a problem. The whole call has to be
    // rejected.
    assert_violation(
        sectored(),
        |_, flash| flash.write(16, &[1; 8]).unwrap(),
        |flash| flash.write(0, &[2; 24]),
        "0x10: it was already written with different data",
    );
    // A unit that was written with the erased value is still written.
    assert_violation(
        sectored(),
        |_, flash| flash.write(0, &[0xff; 8]).unwrap(),
        |flash| flash.write(0, &[1; 8]),
        "different data",
    );
}

#[test]
fn allows_rewrites_up_to_the_limit() {
    for limit in 0..4 {
        assert_violation(
            sectored().with_rewrite_limit(limit),
            move |_, flash| {
                for _ in 0..=limit {
                    flash.write(0, &[1; 8]).unwrap();
                }
            },
            |flash| flash.write(0, &[1; 8]),
            "cannot be written again",
        );
    }
    assert_violation(
        paged(),
        |_, flash| flash.write(0, &[1; 32]).unwrap(),
        |flash| flash.write(0, &[1; 32]),
        "cannot be written again",
    );
}

#[test]
fn counts_rewrites_for_each_unit() {
    // The second write repeats unit 0, and is the first of unit 1.
    let setup = |flash: &mut SimFlash| {
        flash.write(0, &[1; 8]).unwrap();
        flash.write(0, &[1; 16]).unwrap();
    };
    let mut flash = SimFlash::new(sectored(), &board(1));
    setup(&mut flash);
    flash.write(8, &[1; 8]).unwrap();
    assert_violation(
        sectored(),
        |_, flash| setup(flash),
        |flash| flash.write(0, &[1; 8]),
        "cannot be written again",
    );
}

#[test]
fn erase_resets_everything() {
    let board = board(1);
    let mut flash = SimFlash::new(sectored(), &board);
    flash.write(0, &[1; 8]).unwrap();
    flash.write(0, &[1; 8]).unwrap();
    interrupt(&board, &mut flash, Point::Partial, |f| f.write(8, &[1; 8]));
    flash.erase(0, 64).unwrap();
    assert_eq!(flash.unstable_ranges(), []);
    for _ in 0..2 {
        flash.write(0, &[2; 16]).unwrap();
    }
    assert_eq!(flash.inspect(0, 16), Ok(vec![2; 16]));
}

#[test]
fn load_does_not_count_as_an_operation() {
    let board = board(1);
    let mut flash = SimFlash::new(sectored(), &board);
    board.restart(Some(0));
    let mut data = [1; 24];
    data[8..16].fill(0xff);
    flash.load(0, &data);
    flash.load(0, &data);
    assert_eq!(flash.inspect(0, 24), Ok(data.to_vec()));
    assert_eq!(board.points(), 0);

    // Units with data count as written once, and blank ones as erased.
    board.restart(None);
    flash.write(0, &[1; 8]).unwrap();
    flash.write(8, &[3; 8]).unwrap();
    assert_violation(
        sectored(),
        |_, flash| flash.load(0, &[1; 8]),
        |flash| flash.write(0, &[2; 8]),
        "different data",
    );
}

#[test]
fn load_makes_flash_stable() {
    let board = board(1);
    let mut flash = SimFlash::new(sectored(), &board);
    board.restart(Some(1));
    flash.erase(0, 64).unwrap_err();
    // This is before the restart, while the power is still off.
    flash.load(0, &[1; 64]);
    assert_eq!(flash.unstable_ranges(), []);
    assert_eq!(flash.inspect(0, 64), Ok(vec![1; 64]));
}

#[test]
#[should_panic(expected = "not aligned")]
fn load_must_be_aligned() {
    SimFlash::new(sectored(), &board(1)).load(4, &[0; 8]);
}

#[test]
#[should_panic(expected = "out of bounds")]
fn inspect_must_be_in_bounds() {
    let _ = SimFlash::new(sectored(), &board(1)).inspect(120, 9);
}
