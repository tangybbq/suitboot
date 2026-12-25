// SPDX-License-Identifier: Apache-2.0

//! The power supply, which decides when power is lost.

use std::cell::Cell;

/// A point at which a write or erase can be interrupted, in the order that
/// an operation passes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Point {
    /// The operation has barely begun. The old data can still be read, but
    /// is no longer stable.
    Started,
    /// The operation is under way. The range holds a mixture of old, new,
    /// erased and bad data.
    Partial,
    /// The new data can be read, but is not stable yet.
    ApparentlyDone,
    /// The operation is complete, and the new data is stable.
    Finished,
}

impl Point {
    /// Every point, in order.
    const ALL: [Point; 4] = [
        Point::Started,
        Point::Partial,
        Point::ApparentlyDone,
        Point::Finished,
    ];
}

/// Counts the points that operations pass, and cuts the power at one.
#[derive(Debug, Default)]
pub(crate) struct Power {
    limit: Cell<Option<u64>>,
    points: Cell<u64>,
    lost_at: Cell<Option<Point>>,
    adjusted: Cell<u64>,
}

impl Power {
    /// Turn the power on, to be lost after `limit` points have passed.
    pub(crate) fn restart(&self, limit: Option<u64>) {
        self.limit.set(limit);
        self.points.set(0);
        self.lost_at.set(None);
    }

    /// Run one write or erase, returning the point at which it was
    /// interrupted, if it was.
    ///
    /// If the operation is not `interruptible`, a loss during it is moved to
    /// the point where it has finished. It still counts as four points, so
    /// that the numbering of later points does not change.
    pub(crate) fn run_operation(&self, interruptible: bool) -> Option<Point> {
        let before = self.points.get();
        // The limit cannot have been passed already, as the power is on.
        let Some(&(mut point)) = self
            .limit
            .get()
            .and_then(|limit| usize::try_from(limit - before).ok())
            .and_then(|remaining| Point::ALL.get(remaining))
        else {
            self.points.set(before + Point::ALL.len() as u64);
            return None;
        };
        if !interruptible && point != Point::Finished {
            self.adjusted.set(self.adjusted.get() + 1);
            point = Point::Finished;
        }
        self.points.set(before + point as u64 + 1);
        self.lost_at.set(Some(point));
        Some(point)
    }

    pub(crate) fn points(&self) -> u64 {
        self.points.get()
    }

    pub(crate) fn lost_at(&self) -> Option<Point> {
        self.lost_at.get()
    }

    pub(crate) fn adjusted(&self) -> u64 {
        self.adjusted.get()
    }
}
