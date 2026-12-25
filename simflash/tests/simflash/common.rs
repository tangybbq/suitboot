// SPDX-License-Identifier: Apache-2.0

//! Helpers for the other tests.

use std::panic::{AssertUnwindSafe, catch_unwind};

use simflash::{Board, Params, Point, Policy, SimFlash, Unstable};
use suitboot::flash::{Error, Flash};

/// A policy that records, and tolerates a few calls after a power loss.
pub const RECORD: Policy = Policy::Record {
    calls_after_loss: 3,
};

/// Two sectors of 64 bytes, with write units of 8.
pub fn sectored() -> Params {
    Params::new(128, 64, 8).unwrap()
}

/// Four pages of 32 bytes.
pub fn paged() -> Params {
    Params::new(128, 32, 32).unwrap()
}

/// A board that panics on violations, with data that varies on each boot.
pub fn board(seed: u64) -> Board {
    Board::new(seed, Unstable::Varying, Policy::Panic)
}

/// Lose power at `point` of the operation `call`, and restart.
pub fn interrupt(
    board: &Board,
    flash: &mut SimFlash,
    point: Point,
    call: impl FnOnce(&mut SimFlash) -> Result<(), Error>,
) {
    board.restart(Some(point as u64));
    assert_eq!(call(flash), Err(Error::PowerLoss));
    assert_eq!(board.power_lost(), Some(point));
    board.restart(None);
}

/// Check that `call` is a violation, after `setup`, and that its message
/// contains `expected`. Both policies are checked, and in both the call must
/// leave no trace on the device.
pub fn assert_violation(
    params: Params,
    setup: impl Fn(&Board, &mut SimFlash),
    call: impl Fn(&mut dyn Flash) -> Result<(), Error>,
    expected: &str,
) {
    for policy in [Policy::Panic, RECORD] {
        let board = Board::new(1, Unstable::Varying, policy);
        let mut flash = SimFlash::new(params.clone(), &board);
        setup(&board, &mut flash);
        let size = params.size();
        let state = |flash: &SimFlash| {
            (
                flash.inspect(0, size),
                flash.unstable_ranges(),
                board.points(),
            )
        };
        let before = state(&flash);
        assert_eq!(board.first_violation(), None, "setup must be valid");

        let result = catch_unwind(AssertUnwindSafe(|| call(&mut flash)));
        let message = match (policy, result) {
            (Policy::Panic, Err(panic)) => *panic.downcast::<String>().unwrap(),
            (Policy::Record { .. }, Ok(result)) => {
                assert!(result.is_err(), "the violation returned success");
                assert_eq!(board.violations(), 1);
                board.first_violation().unwrap()
            }
            (_, result) => panic!("wrong outcome for {policy:?}: {result:?}"),
        };
        assert!(message.contains(expected), "unexpected message: {message}");
        assert_eq!(state(&flash), before, "the violation had an effect");
    }
}
