// SPDX-License-Identifier: Apache-2.0

//! Several devices on one board.

use simflash::{Board, Policy, SimFlash, Unstable};
use suitboot::flash::{Error, Flash};

use crate::common::{RECORD, board, paged, sectored};

#[test]
fn devices_share_the_limit() {
    for limit in 0..12 {
        let board = board(1);
        let mut first = SimFlash::new(sectored(), &board);
        let mut second = SimFlash::new(paged(), &board);
        board.restart(Some(limit));
        let result = first
            .write(0, &[1; 8])
            .and_then(|()| second.write(0, &[2; 32]))
            .and_then(|()| first.write(8, &[3; 8]));
        assert_eq!(result, Err(Error::PowerLoss));

        // Only the device that was being written is affected.
        let partway = limit % 4 != 3;
        assert_eq!(
            first.unstable_ranges().len(),
            usize::from(limit / 4 != 1 && partway)
        );
        assert_eq!(
            second.unstable_ranges().len(),
            usize::from(limit / 4 == 1 && partway)
        );
    }
}

#[test]
fn a_loss_stops_every_device() {
    let board = Board::new(1, Unstable::Varying, RECORD);
    let mut first = SimFlash::new(sectored(), &board);
    let second = SimFlash::new(sectored(), &board);
    board.restart(Some(0));
    first.write(0, &[1; 8]).unwrap_err();
    assert_eq!(second.read(0, &mut [0; 8]), Err(Error::PowerLoss));
    let message = board.first_violation().unwrap();
    assert!(message.contains("read of 8 bytes at 0x0 after power was lost"));

    board.restart(None);
    second.read(0, &mut [0; 8]).unwrap();
}

#[test]
fn boards_are_independent() {
    let first = Board::new(1, Unstable::Varying, Policy::Panic);
    let second = Board::new(1, Unstable::Varying, Policy::Panic);
    first.restart(Some(0));
    SimFlash::new(sectored(), &first).erase(0, 64).unwrap_err();
    SimFlash::new(sectored(), &second).erase(0, 64).unwrap();
}
