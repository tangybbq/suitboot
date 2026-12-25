// SPDX-License-Identifier: Apache-2.0

//! What to do when the code under test breaks a rule.

use std::cell::{Cell, RefCell};
use std::io::Write;

/// What to do when the code under test breaks a rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    /// Panic, which fails the test at the call that is wrong.
    Panic,

    /// Record the violation and return an error from the call.
    ///
    /// This is for code reached through `extern "C"`, where a panic cannot
    /// unwind and would abort all of the tests. The harness has to check
    /// [`Board::first_violation`](crate::Board::first_violation) once the
    /// code has returned.
    Record {
        /// How many calls to allow after a power loss. Any more abort the
        /// process, since the caller is probably retrying forever and would
        /// never return to the harness.
        calls_after_loss: u32,
    },
}

/// The violations found so far.
#[derive(Debug)]
pub(crate) struct Violations {
    policy: Policy,
    first: RefCell<Option<String>>,
    count: Cell<u64>,
    after_loss: Cell<u32>,
}

impl Violations {
    pub(crate) fn new(policy: Policy) -> Self {
        Violations {
            policy,
            first: RefCell::new(None),
            count: Cell::new(0),
            after_loss: Cell::new(0),
        }
    }

    /// Start counting the calls after a power loss from zero again. The
    /// violations themselves are kept, so that a harness can check once at
    /// the end.
    pub(crate) fn restart(&self) {
        self.after_loss.set(0);
    }

    /// Report a violation. This returns only if they are being recorded.
    pub(crate) fn report(&self, message: String) {
        if self.policy == Policy::Panic {
            panic!("flash violation: {message}");
        }
        self.count.set(self.count.get() + 1);
        self.first.borrow_mut().get_or_insert(message);
    }

    /// Report a call made after power was lost.
    pub(crate) fn report_after_loss(&self, message: String) {
        self.report(message);
        self.after_loss.set(self.after_loss.get().saturating_add(1));
        if let Policy::Record { calls_after_loss } = self.policy
            && self.after_loss.get() > calls_after_loss
        {
            self.abort(calls_after_loss);
        }
    }

    fn abort(&self, allowed: u32) -> ! {
        let first = self.first().unwrap_or_default();
        // Unlike `eprintln!`, this is not captured by the test harness, which
        // will not get to print what it has captured. The process is about to
        // abort, so there is nothing to do if it fails.
        let _ = writeln!(
            std::io::stderr(),
            "simflash: aborting after more than {allowed} calls since power \
             was lost; first violation: {first}"
        );
        std::process::abort();
    }

    pub(crate) fn first(&self) -> Option<String> {
        self.first.borrow().clone()
    }

    pub(crate) fn count(&self) -> u64 {
        self.count.get()
    }
}
