// SPDX-License-Identifier: Apache-2.0

//! What flash reads as after an operation on it was interrupted.

use suitboot::flash::Error;

use crate::board::{Board, Moment};
use crate::draw::Draw;
use crate::params::Params;
use crate::power::Point;

/// The two operations that can be interrupted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Operation {
    Write,
    Erase,
}

/// A write or erase that was interrupted before it finished.
///
/// This holds what the range read as before the operation. The device holds
/// the data that it would have had after it.
#[derive(Debug)]
pub(crate) struct Interruption {
    operation: Operation,
    point: Point,
    moment: Moment,
    /// Where the range starts.
    offset: u32,
    old: Vec<u8>,
    /// For each write unit, whether it had failed to read.
    old_failed: Vec<bool>,
}

/// How the whole range of an interrupted operation appears in one boot.
///
/// Ranges can have thousands of units. If each were chosen separately, the
/// range as a whole would never appear to be intact, or to be complete. Those
/// are the cases that mislead recovery. The same applies to each of several
/// records in one erase sector, so some can be intact while others are not.
enum Appearance {
    Old,
    New,
    /// Each part of the range is chosen separately, using these values.
    Mixed(Draw),
    /// Mixed in one stretch of write units, and old everywhere else.
    Hole(Draw),
}

/// Keys for [`Draw::branch`] that are past the end of any device, for choices that
/// are about a whole range.
const HOLE_START: u64 = u64::MAX;
const HOLE_LEN: u64 = u64::MAX - 1;
const CHECK: u64 = u64::MAX - 2;

impl Interruption {
    pub(crate) fn new(
        operation: Operation,
        point: Point,
        moment: Moment,
        offset: u32,
        old: Vec<u8>,
        old_failed: Vec<bool>,
    ) -> Self {
        Interruption {
            operation,
            point,
            moment,
            offset,
            old,
            old_failed,
        }
    }

    pub(crate) fn operation(&self) -> Operation {
        self.operation
    }

    /// Read the write unit at `offset`. On entry, `unit` has the data that it
    /// would have if the operation had finished.
    pub(crate) fn read_unit(
        &self,
        board: &Board,
        params: &Params,
        offset: u32,
        unit: &mut [u8],
    ) -> Result<(), Error> {
        match self.appearance(board) {
            Appearance::Old => self.read_old(offset, unit),
            Appearance::New => self.read_new(params),
            Appearance::Hole(draw) if !self.is_in_hole(draw, offset, unit.len()) => {
                self.read_old(offset, unit)
            }
            Appearance::Mixed(draw) | Appearance::Hole(draw) if params.has_ecc() => {
                // The data and its ECC only agree if the unit is consistently
                // one thing or another.
                match (
                    draw.branch(offset.into()).value() % 6,
                    params.erased_value(),
                ) {
                    (0, _) => self.read_old(offset, unit),
                    (1, _) => self.read_new(params),
                    // Where erased flash cannot be read, this is as if the erased
                    // value had been written.
                    (2, Some(erased)) => {
                        unit.fill(erased);
                        Ok(())
                    }
                    _ => Err(Error::Ecc),
                }
            }
            Appearance::Mixed(draw) | Appearance::Hole(draw) => {
                let start = (offset - self.offset) as usize;
                for ((byte, &old), at) in unit.iter_mut().zip(&self.old[start..]).zip(offset..) {
                    let value = draw.branch(at.into()).value();
                    match (value % 4, params.erased_value()) {
                        (0, _) => *byte = old,
                        (1, _) => (),
                        (2, Some(erased)) => *byte = erased,
                        _ => *byte = (value >> 32) as u8,
                    }
                }
                Ok(())
            }
        }
    }

    /// Whether the write unit at `offset` looks erased, on a device where erased
    /// flash cannot be read. `can_read` is whether it can be read in this boot.
    ///
    /// The check may measure the cells in another way than a read does, so the two
    /// need not agree, wherever the operation was interrupted. As for reading, this
    /// is often the same for the whole range, as that is what misleads recovery.
    pub(crate) fn looks_erased(&self, board: &Board, offset: u32, can_read: bool) -> bool {
        let draw = board.draw(self.moment);
        let draw = match board.varies(self.moment) {
            Some(boot) => draw.branch(boot),
            None => draw,
        };
        // Without the place and the point, one seed would give the same answer
        // wherever power is lost.
        let draw = draw
            .branch(CHECK)
            .branch(self.offset.into())
            .branch(self.point as u64);
        match draw.value() % 4 {
            0 => true,
            1 => false,
            2 => !can_read,
            _ => draw.branch(offset.into()).value().is_multiple_of(2),
        }
    }

    fn appearance(&self, board: &Board) -> Appearance {
        let draw = board.draw(self.moment);
        let Some(boot) = board.varies(self.moment) else {
            return match self.point {
                Point::Started => Appearance::Old,
                Point::Partial => Self::partial(draw),
                Point::ApparentlyDone | Point::Finished => Appearance::New,
            };
        };
        // From here on, how far the operation got makes no difference. Data
        // that could be read may go bad, and data that could not may recover.
        let draw = draw.branch(boot);
        match draw.value() % 4 {
            0 => Appearance::Old,
            1 => Appearance::New,
            _ => Self::partial(draw),
        }
    }

    /// Something between the old data and the new.
    fn partial(draw: Draw) -> Appearance {
        // These bits are not used to choose between the other appearances.
        if draw.value() >> 32 & 1 == 0 {
            Appearance::Mixed(draw)
        } else {
            Appearance::Hole(draw)
        }
    }

    /// Whether a write unit is in the stretch that is damaged. It has at least
    /// one unit, so a range of only one is always in it.
    fn is_in_hole(&self, draw: Draw, offset: u32, unit_size: usize) -> bool {
        let choose = |key: u64, count: usize| (draw.branch(key).value() % count as u64) as usize;
        let units = self.old.len() / unit_size;
        let start = choose(HOLE_START, units);
        let len = 1 + choose(HOLE_LEN, units - start);
        let unit = (offset - self.offset) as usize / unit_size;
        (start..start + len).contains(&unit)
    }

    /// Read what a unit has if the operation finished, which is there already.
    fn read_new(&self, params: &Params) -> Result<(), Error> {
        if self.operation == Operation::Erase && !params.can_read_erased() {
            return Err(Error::Ecc);
        }
        Ok(())
    }

    fn read_old(&self, offset: u32, unit: &mut [u8]) -> Result<(), Error> {
        let start = (offset - self.offset) as usize;
        if self.old_failed[start / unit.len()] {
            return Err(Error::Ecc);
        }
        unit.copy_from_slice(&self.old[start..start + unit.len()]);
        Ok(())
    }
}
