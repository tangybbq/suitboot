// SPDX-License-Identifier: Apache-2.0

//! What the devices in one simulated system have in common.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use suitboot::flash::Error;

use crate::draw::Draw;
use crate::power::{Point, Power};
use crate::violations::{Policy, Violations};

/// How interrupted flash behaves on later boots.
///
/// In both modes, it reads consistently within one boot, and the first boot
/// after the loss sees what [`Point`] describes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unstable {
    /// Each later boot may see something else. This is what real flash can
    /// do, and recovery from a single loss has to allow for it.
    Varying,

    /// What the first boot sees is kept until
    /// [`Board::upgrade_finished`], after which it varies. The swap assumes
    /// this to recover from further losses.
    Held,
}

/// What the devices in one simulated system have in common: the power
/// supply, the number of boots, and the violations found.
///
/// This is a handle, and its clones refer to the same board. Losing power
/// stops all the devices on it.
#[derive(Clone, Debug)]
pub struct Board(Rc<Shared>);

#[derive(Debug)]
struct Shared {
    seed: u64,
    unstable: Unstable,
    power: Power,
    violations: Violations,
    boot: Cell<u64>,
    /// How many devices have been created.
    devices: Cell<u64>,
    /// The boot in which each upgrade so far finished.
    finished: RefCell<Vec<u64>>,
}

impl Board {
    /// A board with its power on, and no limit on how long it lasts.
    ///
    /// Everything that is left to chance comes from `seed`. A failure can be
    /// reproduced from it, so report it when a test fails.
    pub fn new(seed: u64, unstable: Unstable, policy: Policy) -> Self {
        Board(Rc::new(Shared {
            seed,
            unstable,
            power: Power::default(),
            violations: Violations::new(policy),
            boot: Cell::new(0),
            devices: Cell::new(0),
            finished: RefCell::new(Vec::new()),
        }))
    }

    /// Start the next boot, whether or not power was lost.
    ///
    /// The devices keep their contents. Power will be lost after `limit`
    /// points have passed, so a limit of zero interrupts the first write or
    /// erase as it starts, and a limit of [`points`](Self::points) from a
    /// complete run is just enough to complete it.
    pub fn restart(&self, limit: Option<u64>) {
        self.0.power.restart(limit);
        self.0.violations.restart();
        self.0.boot.set(self.0.boot.get() + 1);
    }

    /// Say that the upgrade has finished.
    ///
    /// Flash that is still unstable is no longer held, and may read
    /// differently from the next boot on. Flash that is interrupted after
    /// this belongs to the next upgrade, and is held until that finishes.
    pub fn upgrade_finished(&self) {
        self.0.finished.borrow_mut().push(self.0.boot.get());
    }

    /// The seed that the board was created with.
    pub fn seed(&self) -> u64 {
        self.0.seed
    }

    /// How many points writes and erases have reached since the last restart,
    /// including the one where power was lost. Each call has four.
    pub fn points(&self) -> u64 {
        self.0.power.points()
    }

    /// Where the interrupted operation was when power was lost, or `None` if
    /// the power is still on.
    pub fn power_lost(&self) -> Option<Point> {
        self.0.power.lost_at()
    }

    /// How many power losses have been moved, since the board was created.
    ///
    /// Interrupting a write that uses the last rewrite of a unit would leave
    /// no allowed way to repair it, other than an erase. The code under test
    /// has no way to know this, so the loss is moved to where the write has
    /// finished.
    pub fn adjusted_losses(&self) -> u64 {
        self.0.power.adjusted()
    }

    /// The first violation that was recorded, if there was one. A restart
    /// does not clear it.
    pub fn first_violation(&self) -> Option<String> {
        self.0.violations.first()
    }

    /// How many violations have been recorded.
    pub fn violations(&self) -> u64 {
        self.0.violations.count()
    }

    /// Report a violation, returning the error for the call that caused it.
    pub(crate) fn violation(&self, message: String) -> Error {
        self.0.violations.report(message);
        Error::Device
    }

    /// Check that the power is on, as every operation needs. `call`
    /// describes the operation.
    pub(crate) fn check_power(&self, call: impl FnOnce() -> String) -> Result<(), Error> {
        if self.power_lost().is_none() {
            return Ok(());
        }
        self.0
            .violations
            .report_after_loss(format!("{} after power was lost", call()));
        Err(Error::PowerLoss)
    }

    /// Run one write or erase. See [`Power::run_operation`].
    pub(crate) fn run_operation(&self, interruptible: bool) -> Option<Point> {
        self.0.power.run_operation(interruptible)
    }

    /// The moment to record for flash that is interrupted now.
    pub(crate) fn now(&self) -> Moment {
        Moment {
            boot: self.0.boot.get(),
            upgrade: self.0.finished.borrow().len(),
        }
    }

    /// The random values for flash that was interrupted at `moment`, which
    /// is enough to identify it, since that can only happen once in a boot.
    pub(crate) fn draw(&self, moment: Moment) -> Draw {
        Draw::new(self.0.seed).branch(moment.boot)
    }

    /// The random values for the initial contents of the next device, which
    /// differ for each one.
    pub(crate) fn draw_contents(&self) -> Draw {
        let device = self.0.devices.get();
        self.0.devices.set(device + 1);
        // This is a boot that is never reached, so these are independent of
        // the values for interrupted flash.
        Draw::new(self.0.seed).branch(u64::MAX).branch(device)
    }

    /// The number of this boot, if flash interrupted at `moment` may read
    /// differently in it than it first did.
    pub(crate) fn varies(&self, moment: Moment) -> Option<u64> {
        let boot = self.0.boot.get();
        let held = match self.0.unstable {
            Unstable::Varying => false,
            Unstable::Held => match self.0.finished.borrow().get(moment.upgrade) {
                // It changes only from the next boot, to be consistent
                // within this one.
                Some(&finished) => boot <= finished,
                None => true,
            },
        };
        (!held && boot > moment.boot + 1).then_some(boot)
    }
}

/// When flash was interrupted.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Moment {
    boot: u64,
    /// The number of upgrades that had finished.
    upgrade: usize,
}
