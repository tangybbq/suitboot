// SPDX-License-Identifier: Apache-2.0

//! A record of the operations that change flash.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use simflash::{Board, SimFlash};
use suitboot::flash::{Error, Flash};

/// An operation that changes flash.
#[derive(Clone, Debug)]
pub(crate) struct Operation {
    device: usize,
    erase: bool,
    range: Range<u32>,
}

/// The operations since the last restart, on every device of one machine.
/// Clones refer to the same record.
#[derive(Clone, Debug, Default)]
pub(crate) struct Trace(Rc<RefCell<Vec<Operation>>>);

impl Trace {
    pub(crate) fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    pub(crate) fn take(&self) -> Vec<Operation> {
        self.0.take()
    }
}

/// For each operation, whether it is followed by more of the same page: it is
/// an erase that is followed by a write at its start, or part of a series of
/// writes that fills what was erased.
///
/// The design treats the erase and the writes of a page as one operation, so
/// a reset between them is not the same as one between pages.
pub(crate) fn within_page(operations: &[Operation]) -> Vec<bool> {
    // What is left to write of the last erase.
    let mut left: Option<(usize, Range<u32>)> = None;
    let mut result = vec![false; operations.len()];
    for (index, operation) in operations.iter().enumerate() {
        let continues = !operation.erase
            && left.as_ref().is_some_and(|(device, range)| {
                *device == operation.device
                    && range.start == operation.range.start
                    && operation.range.end <= range.end
            });
        if continues {
            result[index - 1] = true;
        }
        left = match left {
            _ if operation.erase => Some((operation.device, operation.range.clone())),
            Some((device, range)) if continues => Some((device, operation.range.end..range.end)),
            _ => None,
        };
    }
    result
}

/// A simulated device that records its operations.
#[derive(Debug)]
pub(crate) struct Traced {
    flash: SimFlash,
    board: Board,
    device: usize,
    trace: Trace,
}

impl Traced {
    pub(crate) fn new(flash: SimFlash, board: &Board, device: usize, trace: &Trace) -> Self {
        Traced {
            flash,
            board: board.clone(),
            device,
            trace: trace.clone(),
        }
    }

    pub(crate) fn flash(&self) -> &SimFlash {
        &self.flash
    }

    pub(crate) fn flash_mut(&mut self) -> &mut SimFlash {
        &mut self.flash
    }

    /// Make a call, and record it if it really was an operation. One that is
    /// empty, or a violation, is not.
    fn record(
        &mut self,
        erase: bool,
        range: Range<u32>,
        call: impl FnOnce(&mut SimFlash) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let before = self.board.points();
        let result = call(&mut self.flash);
        if self.board.points() != before {
            self.trace.0.borrow_mut().push(Operation {
                device: self.device,
                erase,
                range,
            });
        }
        result
    }
}

impl Flash for Traced {
    fn size(&self) -> u32 {
        self.flash.size()
    }

    fn erase_size(&self) -> u32 {
        self.flash.erase_size()
    }

    fn write_size(&self) -> u32 {
        self.flash.write_size()
    }

    fn erased_value(&self) -> Option<u8> {
        self.flash.erased_value()
    }

    fn has_ecc(&self) -> bool {
        self.flash.has_ecc()
    }

    fn can_read_erased(&self) -> bool {
        self.flash.can_read_erased()
    }

    fn read(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.flash.read(offset, buf)
    }

    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.flash.read_unstable(offset, buf)
    }

    fn looks_erased(&self, offset: u32, len: u32) -> Result<bool, Error> {
        self.flash.looks_erased(offset, len)
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Error> {
        // These cannot overflow in an operation that is recorded, as it is
        // within the device.
        let range = offset..offset.wrapping_add(data.len() as u32);
        self.record(false, range, |flash| flash.write(offset, data))
    }

    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Error> {
        let range = offset..offset.wrapping_add(len);
        self.record(true, range, |flash| flash.erase(offset, len))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn operation(device: usize, erase: bool, range: Range<u32>) -> Operation {
        Operation {
            device,
            erase,
            range,
        }
    }

    #[test]
    fn finds_what_is_within_a_page() {
        let (erase, write) = (true, false);
        let operations = [
            // One page, in two parts.
            operation(0, erase, 0..8),
            operation(0, write, 0..4),
            operation(0, write, 4..8),
            // A blank page, and then one on another device at the same offset.
            operation(0, erase, 0..8),
            operation(1, erase, 0..8),
            operation(1, write, 0..8),
            // Writes that do not follow an erase.
            operation(1, write, 8..12),
            operation(1, write, 12..16),
            // Not at the start of what was erased.
            operation(0, erase, 0..8),
            operation(0, write, 4..8),
        ];
        let within = within_page(&operations);
        let indices: Vec<_> = (0..operations.len()).filter(|&i| within[i]).collect();
        assert_eq!(indices, [0, 1, 4]);
    }
}
