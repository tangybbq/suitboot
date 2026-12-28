// SPDX-License-Identifier: Apache-2.0

//! The simulated flash device.

use std::ops::Range;
use std::rc::Rc;

use suitboot::flash::{Error, Flash};

use crate::board::Board;
use crate::interruption::{Interruption, Operation};
use crate::params::Params;
use crate::power::Point;

/// A simulated flash device.
///
/// Breaking a constraint of [`Flash`] is a violation, and is dealt with
/// according to the board's [`Policy`](crate::Policy). The call has no
/// effect. These are violations:
///
/// - an operation that is not aligned, or goes past the end of the device
/// - writing different data to a unit that is not erased, including one where
///   a write was interrupted
/// - writing a unit again more often than its device allows
/// - writing after an interrupted erase, without erasing again
/// - [`read`](Flash::read) of an unstable range, even if its data is right
/// - [`looks_erased`](Flash::looks_erased) for no bytes, or on a device that needs
///   no erase
/// - any operation after power was lost, until the board is restarted
///
/// The three about writing do not apply to memory that needs no erase. There,
/// an erase that is valid does nothing. It is not an operation that can be
/// interrupted, and does not make unstable flash stable.
///
/// A write or erase of no bytes does nothing, and cannot be interrupted.
///
/// If [erased flash cannot be read](Params::with_unreadable_erased), both ways to
/// read it fail with bad ECC. After an interruption, `looks_erased` can then give
/// either answer, whatever a read gives. On other devices it compares what is read.
#[derive(Debug)]
pub struct SimFlash {
    board: Board,
    params: Params,
    /// The contents. For a unit that was interrupted, this is what it would
    /// contain if the operation had finished.
    data: Vec<u8>,
    units: Vec<Unit>,
    /// See [`SimFlash::set_expendable`].
    expendable: Range<usize>,
    exhausted: u32,
}

/// What is known about one write unit, other than its data.
#[derive(Clone, Debug)]
struct Unit {
    state: State,
    /// How many times it was written since the last erase, after the first
    /// time. Writes that were interrupted count as well.
    rewrites: u32,
}

#[derive(Clone, Debug)]
enum State {
    Erased,
    Written,
    Interrupted(Rc<Interruption>),
    /// See [`SimFlash::damage`].
    Damaged,
}

impl Unit {
    const ERASED: Unit = Unit {
        state: State::Erased,
        rewrites: 0,
    };

    const WRITTEN: Unit = Unit {
        state: State::Written,
        rewrites: 0,
    };

    /// The state after a write to this unit, whether or not it completes.
    fn after_write(&self, state: State) -> Unit {
        let rewrites = match self.state {
            State::Erased => 0,
            // Memory that needs no erase has no limit, and may get here any
            // number of times.
            _ => self.rewrites.saturating_add(1),
        };
        Unit { state, rewrites }
    }

    fn interruption(&self) -> Option<&Interruption> {
        match &self.state {
            State::Interrupted(interruption) => Some(interruption),
            _ => None,
        }
    }
}

impl SimFlash {
    /// An erased device on `board`.
    ///
    /// If the device needs no erase, it has arbitrary contents instead. They
    /// depend on the board's seed, and on how many devices it already has.
    pub fn new(params: Params, board: &Board) -> Self {
        let contents = board.draw_contents();
        let (data, unit) = match params.erased_value() {
            Some(erased) => (vec![erased; params.size() as usize], Unit::ERASED),
            None => {
                let byte = |offset: u32| contents.branch(offset.into()).value() as u8;
                ((0..params.size()).map(byte).collect(), Unit::WRITTEN)
            }
        };
        SimFlash {
            board: board.clone(),
            data,
            units: vec![unit; (params.size() / params.write_size()) as usize],
            params,
            expendable: 0..0,
            exhausted: 0,
        }
    }

    /// The parameters of the device.
    pub fn params(&self) -> &Params {
        &self.params
    }

    /// Set contents directly, as a programmer would before a test.
    ///
    /// This does not count as an operation, and works while the power is off.
    /// The range becomes stable, whatever was there before. As with most
    /// programmers, units that would be blank are left erased, so they can
    /// still be written. If the device needs no erase, there are none. If erased
    /// flash cannot be read, blank units are written as well, as the data could not
    /// be read back. [`load_erased`](Self::load_erased) leaves them erased.
    ///
    /// # Panics
    ///
    /// If the range is not aligned to the write size, or not within the
    /// device. This does not depend on the policy, as it is a mistake in the
    /// test and not in the code being tested.
    pub fn load(&mut self, offset: u32, data: &[u8]) {
        let range = self.harness_range("load", offset, data.len());
        let write_size = self.params.write_size() as usize;
        assert!(
            range.start.is_multiple_of(write_size) && data.len().is_multiple_of(write_size),
            "load of {} bytes at {offset:#x} is not aligned to the write size",
            data.len()
        );
        self.data[range.clone()].copy_from_slice(data);
        let left_out = self
            .params
            .erased_value()
            .filter(|_| self.params.can_read_erased());
        let units = self.units_in(&range);
        for (unit, bytes) in self.units[units].iter_mut().zip(data.chunks(write_size)) {
            let blank = bytes.iter().all(|&byte| Some(byte) == left_out);
            *unit = if blank { Unit::ERASED } else { Unit::WRITTEN };
        }
    }

    /// Make a range erased, as a programmer would before a test. As with
    /// [`load`](Self::load), this is not an operation, and the range becomes stable.
    ///
    /// # Panics
    ///
    /// If the range is not aligned to the write size, or not within the device, or
    /// the device needs no erase.
    pub fn load_erased(&mut self, offset: u32, len: u32) {
        let erased = self.params.erased_value();
        let erased = erased.expect("the device should need an erase");
        self.load(offset, &vec![erased; len as usize]);
        let range = self.harness_range("load_erased", offset, len as usize);
        let units = self.units_in(&range);
        self.units[units].fill(Unit::ERASED);
    }

    /// Set contents that are unstable, as an application would leave them if it began
    /// to replace them and was reset. As with [`load`](Self::load), this is not an
    /// operation.
    ///
    /// They still read right in this boot and the next, and for as long as
    /// interrupted flash [is held](crate::Unstable::Held).
    ///
    /// # Panics
    ///
    /// As for that.
    pub fn load_unstable(&mut self, offset: u32, data: &[u8]) {
        self.load(offset, data);
        let range = self.harness_range("load_unstable", offset, data.len());
        let (operation, unfinished) = match self.params.erased_value() {
            Some(erased) => (Operation::Erase, vec![erased; data.len()]),
            None => (Operation::Write, data.iter().map(|byte| !byte).collect()),
        };
        let state = self.interrupt(operation, Point::Started, &range);
        let units = self.units_in(&range);
        self.units[units].fill(Unit { state, rewrites: 0 });
        self.data[range].copy_from_slice(&unfinished);
    }

    /// Make the unit at `offset` have bad ECC, as if it had worn out or been
    /// interrupted long ago. See [`damage_range`](Self::damage_range).
    ///
    /// # Panics
    ///
    /// As for that.
    pub fn damage(&mut self, offset: u32) {
        self.damage_range(offset, self.params.write_size());
    }

    /// Make every unit in a range have bad ECC.
    ///
    /// It is stable, always fails to read, and does not look erased, until it is
    /// erased, or written if the device needs no erase. As with
    /// [`load`](Self::load), this is not an operation.
    ///
    /// # Panics
    ///
    /// If the range is not aligned to the write size, or not within the device,
    /// or the device has no ECC.
    pub fn damage_range(&mut self, offset: u32, len: u32) {
        let write_size = self.params.write_size();
        let range = self.harness_range("damage", offset, len as usize);
        assert!(self.params.has_ecc(), "the device has no ECC");
        assert!(
            offset.is_multiple_of(write_size) && len.is_multiple_of(write_size),
            "damage to {len} bytes at {offset:#x} is not aligned"
        );
        let units = self.units_in(&range);
        self.units[units].fill(Unit {
            state: State::Damaged,
            rewrites: 0,
        });
    }

    /// Look at contents directly, with the result that an unstable read
    /// would have in this boot.
    ///
    /// This does not count as an operation, and works while the power is off,
    /// when it gives what the next boot will see.
    ///
    /// # Panics
    ///
    /// If the range is not within the device.
    pub fn inspect(&self, offset: u32, len: u32) -> Result<Vec<u8>, Error> {
        let range = self.harness_range("inspect", offset, len as usize);
        let mut data = vec![0; range.len()];
        self.fetch(range, &mut data)?;
        Ok(data)
    }

    /// Whether a range looks erased in this boot. As with
    /// [`inspect`](Self::inspect), this does not count as an operation.
    ///
    /// # Panics
    ///
    /// If the range is not within the device.
    pub fn inspect_erased(&self, offset: u32, len: u32) -> bool {
        let range = self.harness_range("inspect_erased", offset, len as usize);
        self.units_in(&range)
            .all(|index| self.is_unit_erased(index))
    }

    /// The ranges that are unstable, in order, with adjacent ones combined.
    pub fn unstable_ranges(&self) -> Vec<Range<u32>> {
        let write_size = self.params.write_size();
        let mut ranges: Vec<Range<u32>> = Vec::new();
        for (index, unit) in self.units.iter().enumerate() {
            if unit.interruption().is_none() {
                continue;
            }
            let start = index as u32 * write_size;
            match ranges.last_mut() {
                Some(last) if last.end == start => last.end += write_size,
                _ => ranges.push(start..start + write_size),
            }
        }
        ranges
    }

    /// Say that the code under test does not depend on being able to repeat writes
    /// in `range`, which is in whole units.
    ///
    /// A write there that uses the last rewrite can be interrupted, and one after
    /// that is not a violation. It fails, or the device does not notice and the
    /// contents become wrong. The seed of the board decides which.
    pub fn set_expendable(&mut self, range: Range<u32>) {
        self.expendable = range.start as usize..range.end as usize;
    }

    /// How many writes there were that had no rewrites left, where that is not a
    /// violation.
    pub fn exhausted(&self) -> u32 {
        self.exhausted
    }

    fn is_expendable(&self, range: &Range<usize>) -> bool {
        self.expendable.start <= range.start && range.end <= self.expendable.end
    }

    fn harness_range(&self, name: &str, offset: u32, len: usize) -> Range<usize> {
        self.range(offset, len)
            .unwrap_or_else(|| panic!("{name} of {len} bytes at {offset:#x} is out of bounds"))
    }

    /// The range of `data` for an operation, if it is within the device.
    fn range(&self, offset: u32, len: usize) -> Option<Range<usize>> {
        let start = offset as usize;
        let end = start.checked_add(len)?;
        (end <= self.data.len()).then_some(start..end)
    }

    /// The units that a range touches.
    fn units_in(&self, range: &Range<usize>) -> Range<usize> {
        let write_size = self.params.write_size() as usize;
        if range.is_empty() {
            return 0..0;
        }
        range.start / write_size..range.end.div_ceil(write_size)
    }

    /// The checks that apply to every operation, giving the range that it
    /// covers.
    fn check(
        &self,
        name: &str,
        offset: u32,
        len: usize,
        alignment: u32,
    ) -> Result<Range<usize>, Error> {
        let call = || format!("{name} of {len} bytes at {offset:#x}");
        self.board.check_power(call)?;
        if !offset.is_multiple_of(alignment) || !len.is_multiple_of(alignment as usize) {
            return Err(self
                .board
                .violation(format!("{} is not aligned to {alignment}", call())));
        }
        self.range(offset, len)
            .ok_or_else(|| self.board.violation(format!("{} is out of bounds", call())))
    }

    /// Check that `data` may be written to `range`, unit by unit. The result is
    /// whether the device does it. If not, that is not a violation.
    fn check_write(&self, range: &Range<usize>, data: &[u8]) -> Result<bool, Error> {
        let Some(limit) = self.params.rewrite_limit() else {
            return Ok(true);
        };
        let mut is_exhausted = false;
        let write_size = self.params.write_size() as usize;
        for (index, new) in self.units_in(range).zip(data.chunks(write_size)) {
            let unit = &self.units[index];
            let start = index * write_size;
            let problem = match &unit.state {
                State::Erased => continue,
                State::Interrupted(interruption)
                    if interruption.operation() == Operation::Erase =>
                {
                    "its erase was interrupted, and has to be repeated"
                }
                State::Damaged => "it has bad ECC, and has to be erased",
                // The contents became wrong when it was exhausted before.
                _ if unit.rewrites == u32::MAX && self.is_expendable(range) => {
                    is_exhausted = true;
                    continue;
                }
                _ if self.data[start..start + write_size] != *new => {
                    "it was already written with different data"
                }
                _ if unit.rewrites >= limit && self.is_expendable(range) => {
                    is_exhausted = true;
                    continue;
                }
                _ if unit.rewrites >= limit => "it cannot be written again without an erase",
                _ => continue,
            };
            return Err(self
                .board
                .violation(format!("write to the unit at {start:#x}: {problem}")));
        }
        Ok(!is_exhausted)
    }

    /// Whether a write to `range` would leave a unit that cannot be written
    /// again, having already been written before.
    fn uses_last_rewrite(&self, range: &Range<usize>) -> bool {
        let Some(limit) = self.params.rewrite_limit() else {
            return false;
        };
        self.units[self.units_in(range)]
            .iter()
            .any(|unit| !matches!(unit.state, State::Erased) && unit.rewrites + 1 >= limit)
    }

    /// Copy out what the current boot sees.
    fn fetch(&self, range: Range<usize>, buf: &mut [u8]) -> Result<(), Error> {
        buf.copy_from_slice(&self.data[range.clone()]);
        let write_size = self.params.write_size() as usize;
        for index in self.units_in(&range) {
            let interruption = match &self.units[index].state {
                State::Damaged => return Err(Error::Ecc),
                State::Interrupted(interruption) => interruption,
                State::Erased if !self.params.can_read_erased() => return Err(Error::Ecc),
                State::Erased | State::Written => continue,
            };
            let start = index * write_size;
            let mut unit = self.data[start..start + write_size].to_vec();
            interruption.read_unit(&self.board, &self.params, start as u32, &mut unit)?;

            // The read may cover only part of the unit.
            let from = start.max(range.start);
            let to = (start + write_size).min(range.end);
            buf[from - range.start..to - range.start]
                .copy_from_slice(&unit[from - start..to - start]);
        }
        Ok(())
    }

    /// Whether the current boot finds that a unit looks erased.
    fn is_unit_erased(&self, index: usize) -> bool {
        let write_size = self.params.write_size() as usize;
        let start = index * write_size;
        let mut data = vec![0; write_size];
        let read = self.fetch(start..start + write_size, &mut data);
        if self.params.can_read_erased() {
            let erased = self.params.erased_value();
            return read.is_ok() && data.iter().all(|&byte| Some(byte) == erased);
        }
        match &self.units[index].state {
            State::Erased => true,
            State::Written | State::Damaged => false,
            State::Interrupted(interruption) => {
                interruption.looks_erased(&self.board, start as u32, read.is_ok())
            }
        }
    }

    /// Record that an operation on `range` is about to be interrupted, while
    /// the old contents are still there.
    fn interrupt(&self, operation: Operation, point: Point, range: &Range<usize>) -> State {
        let write_size = self.params.write_size() as usize;
        let mut old = self.data[range.clone()].to_vec();
        let old_failed = old
            .chunks_mut(write_size)
            .zip((range.start..).step_by(write_size))
            .map(|(unit, start)| self.fetch(start..start + write_size, unit).is_err())
            .collect();
        State::Interrupted(Rc::new(Interruption::new(
            operation,
            point,
            self.board.now(),
            range.start as u32,
            old,
            old_failed,
        )))
    }
}

impl Flash for SimFlash {
    fn size(&self) -> u32 {
        self.params.size()
    }

    fn erase_size(&self) -> u32 {
        self.params.erase_size()
    }

    fn write_size(&self) -> u32 {
        self.params.write_size()
    }

    fn erased_value(&self) -> Option<u8> {
        self.params.erased_value()
    }

    fn has_ecc(&self) -> bool {
        self.params.has_ecc()
    }

    fn can_read_erased(&self) -> bool {
        self.params.can_read_erased()
    }

    fn read(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        let range = self.check("read", offset, buf.len(), 1)?;
        let units = self.units_in(&range);
        if self.units[units]
            .iter()
            .any(|unit| unit.interruption().is_some())
        {
            return Err(self.board.violation(format!(
                "read of {} bytes at {offset:#x} includes unstable data",
                buf.len()
            )));
        }
        self.fetch(range, buf)
    }

    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        let range = self.check("read_unstable", offset, buf.len(), 1)?;
        self.fetch(range, buf)
    }

    fn looks_erased(&self, offset: u32, len: u32) -> Result<bool, Error> {
        let range = self.check(
            "looks_erased",
            offset,
            len as usize,
            self.params.write_size(),
        )?;
        let problem = if range.is_empty() {
            "it is empty"
        } else if self.params.erased_value().is_none() {
            "the device needs no erase"
        } else {
            return Ok(self.inspect_erased(offset, len));
        };
        Err(self.board.violation(format!(
            "looks_erased of {len} bytes at {offset:#x}: {problem}"
        )))
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Error> {
        let range = self.check("write", offset, data.len(), self.params.write_size())?;
        let is_allowed = self.check_write(&range, data)?;
        if range.is_empty() {
            return Ok(());
        }
        if !is_allowed {
            self.exhausted += 1;
            if self.board.seed().is_multiple_of(2) {
                return Err(Error::Device);
            }
            self.data[range.clone()].copy_from_slice(data);
            self.data[range.start] ^= 1;
            let units = self.units_in(&range);
            self.units[units].fill(Unit {
                state: State::Written,
                rewrites: u32::MAX,
            });
            return Ok(());
        }

        let can_lose = self.is_expendable(&range) || !self.uses_last_rewrite(&range);
        let lost_at = self.board.run_operation(can_lose);
        let state = match lost_at {
            None | Some(Point::Finished) => State::Written,
            Some(point) => self.interrupt(Operation::Write, point, &range),
        };
        let units = self.units_in(&range);
        for unit in &mut self.units[units] {
            *unit = unit.after_write(state.clone());
        }
        self.data[range].copy_from_slice(data);
        lost_at.map_or(Ok(()), |_| Err(Error::PowerLoss))
    }

    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Error> {
        let range = self.check("erase", offset, len as usize, self.params.erase_size())?;
        let Some(erased) = self.params.erased_value() else {
            return Ok(());
        };
        if range.is_empty() {
            return Ok(());
        }

        let lost_at = self.board.run_operation(true);
        let state = match lost_at {
            None | Some(Point::Finished) => State::Erased,
            Some(point) => self.interrupt(Operation::Erase, point, &range),
        };
        let units = self.units_in(&range);
        self.units[units].fill(Unit { state, rewrites: 0 });
        self.data[range].fill(erased);
        lost_at.map_or(Ok(()), |_| Err(Error::PowerLoss))
    }
}
