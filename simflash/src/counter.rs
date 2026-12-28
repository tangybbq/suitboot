// SPDX-License-Identifier: Apache-2.0

//! The simulated security counter.

use std::cell::RefCell;
use std::rc::Rc;

use suitboot::flash::Error;

use crate::board::Board;
use crate::power::Point;

/// A counter that can only go up, on the same board as the flash.
///
/// Raising it is one operation, which passes the same points as a write. If power is
/// lost at the first of them, the counter keeps the old value. At the last two it has the
/// new one, and in between either, which depends on the seed. It never changes again by
/// itself.
///
/// These are violations, and have no effect:
///
/// - raising it to what it is, or lower
/// - raising it above its highest value
/// - any use after power was lost, until the board is restarted
///
/// This is a handle, and its clones refer to the same counter.
#[derive(Clone, Debug)]
pub struct SimCounter {
    board: Board,
    state: Rc<RefCell<State>>,
}

#[derive(Debug)]
struct State {
    value: u64,
    highest: u64,
    read_failure: Option<Error>,
    raise_failure: Option<Error>,
    raises: u64,
}

impl SimCounter {
    /// A counter that is zero, and can have any value.
    pub fn new(board: &Board) -> Self {
        SimCounter {
            board: board.clone(),
            state: Rc::new(RefCell::new(State {
                value: 0,
                highest: u64::MAX,
                read_failure: None,
                raise_failure: None,
                raises: 0,
            })),
        }
    }

    /// Set the value directly, as in a factory.
    pub fn load(&self, value: u64) {
        self.state.borrow_mut().value = value;
    }

    /// The value, as a test sees it. This always works.
    pub fn inspect(&self) -> u64 {
        self.state.borrow().value
    }

    /// Set the largest value that the counter can store.
    pub fn set_highest(&self, highest: u64) {
        self.state.borrow_mut().highest = highest;
    }

    /// Make every read fail from now on, or work again.
    pub fn fail_reads(&self, error: Option<Error>) {
        self.state.borrow_mut().read_failure = error;
    }

    /// Make every raise fail from now on without an effect, or work again.
    pub fn fail_raises(&self, error: Option<Error>) {
        self.state.borrow_mut().raise_failure = error;
    }

    /// How many times a raise was started, whether or not power was lost during it.
    pub fn raises(&self) -> u64 {
        self.state.borrow().raises
    }

    /// Read the value, as the code under test.
    pub fn read(&self) -> Result<u64, Error> {
        self.board
            .check_power(|| "read of the security counter".into())?;
        let state = self.state.borrow();
        state.read_failure.map_or(Ok(state.value), Err)
    }

    /// The largest value that the counter can store, as the code under test asks for it.
    pub fn highest(&self) -> u64 {
        // This cannot fail, but the board records the violation.
        let _ = self
            .board
            .check_power(|| "use of the security counter".into());
        self.state.borrow().highest
    }

    /// Raise the counter, as the code under test.
    pub fn raise(&self, value: u64) -> Result<(), Error> {
        self.board
            .check_power(|| format!("raise of the security counter to {value}"))?;
        let mut state = self.state.borrow_mut();
        if value <= state.value || value > state.highest {
            return Err(self.board.violation(format!(
                "raise of the security counter from {} to {value}, where {} is the highest",
                state.value, state.highest
            )));
        }
        if let Some(error) = state.raise_failure {
            return Err(error);
        }
        state.raises += 1;
        let lost_at = self.board.run_operation(true);
        let is_raised = match lost_at {
            Some(Point::Started) => false,
            Some(Point::Partial) => self.board.draw(self.board.now()).value() & 1 == 1,
            Some(Point::ApparentlyDone | Point::Finished) | None => true,
        };
        if is_raised {
            state.value = value;
        }
        lost_at.map_or(Ok(()), |_| Err(Error::PowerLoss))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Policy, Unstable};

    fn counter(seed: u64, limit: Option<u64>) -> SimCounter {
        let policy = Policy::Record {
            calls_after_loss: 10,
        };
        let board = Board::new(seed, Unstable::Varying, policy);
        board.restart(limit);
        let counter = SimCounter::new(&board);
        counter.load(3);
        counter
    }

    #[test]
    fn a_loss_leaves_the_old_or_the_new_value_for_good() {
        let mut seen = Vec::new();
        for seed in 0..20 {
            for limit in 0..4 {
                let counter = counter(seed, Some(limit));
                assert_eq!(counter.raise(5), Err(Error::PowerLoss));
                counter.board.restart(None);
                let value = counter.read().unwrap();
                match limit {
                    0 => assert_eq!(value, 3),
                    1 => seen.push(value),
                    _ => assert_eq!(value, 5),
                }
                for _ in 0..5 {
                    counter.board.restart(None);
                    assert_eq!(counter.read(), Ok(value));
                }
                assert_eq!(counter.board.violations(), 0);
            }
        }
        assert!(seen.contains(&3) && seen.contains(&5) && seen.len() == 20);
    }

    #[test]
    fn a_raise_that_is_not_one_is_a_violation() {
        for value in [0, 2, 3, 11] {
            let counter = counter(1, None);
            counter.set_highest(10);
            assert_eq!(counter.raise(value), Err(Error::Device));
            assert_eq!(counter.board.violations(), 1);
            assert_eq!((counter.inspect(), counter.raises()), (3, 0));
        }
        let counter = counter(1, None);
        counter.set_highest(10);
        assert_eq!(counter.raise(10), Ok(()));
        assert_eq!((counter.inspect(), counter.raises()), (10, 1));
        assert_eq!(counter.board.violations(), 0);
        assert_eq!(counter.board.points(), 4);
    }

    #[test]
    fn any_use_after_a_loss_is_a_violation() {
        let uses: [fn(&SimCounter); 3] = [
            |counter| assert_eq!(counter.read(), Err(Error::PowerLoss)),
            |counter| assert_eq!(counter.raise(9), Err(Error::PowerLoss)),
            |counter| assert_eq!(counter.highest(), u64::MAX),
        ];
        for call in uses {
            let counter = counter(1, Some(3));
            assert_eq!(counter.raise(5), Err(Error::PowerLoss));
            assert_eq!(counter.board.violations(), 0);
            call(&counter);
            assert!(counter.board.first_violation().is_some());
            assert_eq!(counter.inspect(), 5);
        }
    }

    #[test]
    fn it_can_be_made_to_fail() {
        let counter = counter(1, None);
        counter.fail_reads(Some(Error::Device));
        counter.fail_raises(Some(Error::Crypto));
        assert_eq!(counter.read(), Err(Error::Device));
        assert_eq!(counter.raise(4), Err(Error::Crypto));
        assert_eq!((counter.inspect(), counter.raises()), (3, 0));
        counter.fail_reads(None);
        counter.fail_raises(None);
        assert_eq!(counter.raise(4), Ok(()));
        assert_eq!(counter.read(), Ok(4));
        assert_eq!(counter.board.violations(), 0);
    }
}
