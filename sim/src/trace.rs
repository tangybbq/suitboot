// SPDX-License-Identifier: Apache-2.0

//! A record of the operations that change flash, and a check on what is read.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ops::Range;
use std::rc::Rc;

use simflash::{Board, SimCounter, SimFlash};
use suitboot::flash::{Error, Flash};
use suitboot::layout::Slot;

use crate::config::Slots;

/// An operation that changes flash, or raises the security counter.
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

/// Where the code may read, given the sizes of the two images of an upgrade. Clones
/// refer to the same limits.
///
/// This goes by the sizes alone. It does not matter what is past the end of an image,
/// or whether reading it would fail.
#[derive(Clone, Debug, Default)]
pub(crate) struct ReadLimits(Rc<RefCell<Limited>>);

#[derive(Debug, Default)]
struct Limited {
    limits: Option<Limits>,
    /// The first read that went too far. This is never cleared.
    excess: Option<String>,
}

/// The limits of one upgrade.
#[derive(Debug)]
pub(crate) struct Limits {
    pub(crate) slots: Slots,
    pub(crate) page_size: u32,
    /// Where the trailer starts in the upgrade slot. All of that can be read.
    pub(crate) trailer: u32,
    /// How much of the start of the upgrade slot can be read as a mark, whatever is
    /// there.
    pub(crate) mark: u32,
    /// The size of the image that is in the primary slot at first.
    pub(crate) old: u32,
    /// The size of the one that is at the start of the upgrade slot.
    pub(crate) new: u32,
    /// Whether the new image was installed, and is what the primary slot has in the pages
    /// that were not changed since.
    pub(crate) is_installed: bool,
    /// The pages that the code has changed since then: the device, and the offset.
    pub(crate) changed: BTreeSet<(usize, u32)>,
}

impl Limits {
    /// How much of a page of a slot can be read. Before the code changes it, that is
    /// what the image there has. After that, it can be from either image.
    fn readable(&self, is_primary: bool, page: u32, is_changed: bool) -> u32 {
        let part = |size: u32, page: u32| {
            let start = page * self.page_size;
            size.saturating_sub(start).min(self.page_size)
        };
        let old_page = if is_primary {
            Some(page)
        } else {
            // The old image goes one page further in the upgrade slot.
            page.checked_sub(1)
        };
        let old = old_page.map_or(0, |page| part(self.old, page));
        let new = part(self.new, page);
        match (is_changed, is_primary) {
            (true, _) => old.max(new),
            (false, true) if !self.is_installed => old,
            // This is in the same place in both slots.
            (false, _) => new,
        }
    }

    /// Whether every byte of a range can be read.
    fn allows(&self, device: usize, range: Range<u32>) -> bool {
        let mut at = range.start;
        while at < range.end {
            let (primary, upgrade) = (self.slots.primary(), self.slots.upgrade());
            let holds = |slot: Slot| {
                slot.device() == device
                    && (slot.offset()..slot.offset() + slot.size()).contains(&at)
            };
            let slot = if holds(primary) {
                primary
            } else if holds(upgrade) {
                upgrade
            } else {
                return false;
            };
            let is_primary = slot == primary;
            let offset = at - slot.offset();
            if !is_primary && offset >= self.trailer {
                return range.end <= slot.offset() + slot.size();
            }
            let page = offset / self.page_size;
            let start = slot.offset() + page * self.page_size;
            let mut readable =
                self.readable(is_primary, page, self.changed.contains(&(device, start)));
            if !is_primary && page == 0 {
                readable = readable.max(self.mark);
            }
            let trailer = upgrade.offset() + self.trailer;
            let end = range.end.min(start + self.page_size);
            let end = if is_primary { end } else { end.min(trailer) };
            if end > start + readable {
                return false;
            }
            at = end;
        }
        true
    }
}

impl ReadLimits {
    pub(crate) fn set(&self, limits: Option<Limits>) {
        self.0.borrow_mut().limits = limits;
    }

    /// The new image is now in the primary slot, and may have written past its end.
    pub(crate) fn installed(&self) {
        if let Some(limits) = &mut self.0.borrow_mut().limits {
            limits.is_installed = true;
            let slot = limits.slots.primary();
            let range = slot.offset()..slot.offset() + slot.size();
            limits
                .changed
                .retain(|(device, page)| *device != slot.device() || !range.contains(page));
        }
    }

    pub(crate) fn excess(&self) -> Option<String> {
        self.0.borrow().excess.clone()
    }

    fn check(&self, device: usize, offset: u32, len: usize) {
        let mut limited = self.0.borrow_mut();
        let Some(limits) = &limited.limits else {
            return;
        };
        let range = offset..offset.saturating_add(len as u32);
        if limited.excess.is_none() && !limits.allows(device, range) {
            limited.excess = Some(format!(
                "read of {len} bytes at {offset:#x} in device {device}, past the end of an \
                 image: {limits:x?}"
            ));
        }
    }

    /// The code has changed this range, so it can have either image.
    pub(crate) fn change(&self, device: usize, range: &Range<u32>) {
        if let Some(limits) = &mut self.0.borrow_mut().limits {
            let first = range.start - range.start % limits.page_size;
            let pages = (first..range.end).step_by(limits.page_size as usize);
            limits.changed.extend(pages.map(|start| (device, start)));
        }
    }
}

/// A simulated device that records its operations, and checks what is read.
#[derive(Debug)]
pub(crate) struct Traced {
    flash: SimFlash,
    board: Board,
    device: usize,
    trace: Trace,
    limits: ReadLimits,
}

impl Traced {
    pub(crate) fn new(
        flash: SimFlash,
        board: &Board,
        device: usize,
        trace: &Trace,
        limits: &ReadLimits,
    ) -> Self {
        Traced {
            flash,
            board: board.clone(),
            device,
            trace: trace.clone(),
            limits: limits.clone(),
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
            self.limits.change(self.device, &range);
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
        self.limits.check(self.device, offset, buf.len());
        self.flash.read(offset, buf)
    }

    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.limits.check(self.device, offset, buf.len());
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

/// The security counter of a simulated system, with the same record. Clones refer to the
/// same counter.
#[derive(Clone, Debug)]
pub struct Counter {
    counter: SimCounter,
    board: Board,
    trace: Trace,
}

impl Counter {
    /// What an operation has in place of the device.
    const DEVICE: usize = usize::MAX;

    pub(crate) fn new(board: &Board, trace: &Trace) -> Self {
        Counter {
            counter: SimCounter::new(board),
            board: board.clone(),
            trace: trace.clone(),
        }
    }

    /// The counter itself, to prepare it, and to look at it.
    pub fn sim(&self) -> &SimCounter {
        &self.counter
    }

    /// Raise it, and record that if it really was an operation.
    pub fn record_raise(&self, value: u64) -> Result<(), Error> {
        let before = self.board.points();
        let result = self.counter.raise(value);
        if self.board.points() != before {
            self.trace.0.borrow_mut().push(Operation {
                device: Self::DEVICE,
                erase: false,
                range: 0..0,
            });
        }
        result
    }
}

#[cfg(feature = "rollback-counter")]
impl suitboot::counter::SecurityCounter for Counter {
    fn read(&mut self) -> Result<u64, Error> {
        self.counter.read()
    }

    fn raise(&mut self, value: u64) -> Result<(), Error> {
        self.record_raise(value)
    }

    fn highest(&self) -> u64 {
        self.counter.highest()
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

    /// Two slots of four pages, with 16 bytes in each. The trailer starts in the
    /// middle of the last page.
    fn limits(old: u32, new: u32) -> Limits {
        Limits {
            slots: Slots::new(Slot::new(0, 16, 64), Slot::new(1, 0, 64)),
            page_size: 16,
            trailer: 56,
            mark: 4,
            old,
            new,
            is_installed: false,
            changed: BTreeSet::new(),
        }
    }

    #[test]
    fn reads_end_with_the_image_that_is_there() {
        let limits = limits(20, 40);
        // The primary slot has the old image.
        assert!(limits.allows(0, 16..36));
        for bad in [15..17, 16..37, 35..37, 36..37, 48..49, 79..81] {
            assert!(!limits.allows(0, bad.clone()), "{bad:?}");
        }
        assert!(limits.allows(1, 0..40));
        for bad in [0..41, 40..41, 40..56, 55..57, 56..65, 64..65] {
            assert!(!limits.allows(1, bad.clone()), "{bad:?}");
        }
        assert!(limits.allows(1, 56..64));
        // Nothing is read, wherever that is.
        assert!(limits.allows(1, 40..40));
    }

    #[test]
    fn a_page_that_was_changed_can_have_either_image() {
        let mut limits = limits(20, 40);
        // These are the second and third pages of both slots.
        limits.changed = [(0, 32), (0, 48), (1, 16), (1, 32)].into();
        assert!(limits.allows(0, 16..56));
        assert!(!limits.allows(0, 16..57));
        // The old image ends in the third page, before the new one.
        assert!(limits.allows(1, 0..40) && !limits.allows(1, 40..41));
        limits.old = 30;
        assert!(limits.allows(1, 0..46) && !limits.allows(1, 46..47));
    }

    #[test]
    fn a_new_image_can_write_past_its_end() {
        let mut limits = limits(40, 20);
        limits.changed = [(0, 16), (1, 32)].into();
        let limited = ReadLimits::default();
        limited.set(Some(limits));
        limited.check(0, 16, 40);
        assert_eq!(limited.excess(), None);
        limited.installed();
        limited.check(0, 16, 20);
        limited.check(1, 32, 16);
        assert_eq!(limited.excess(), None);
        limited.check(0, 16, 21);
        assert!(limited.excess().is_some());
    }

    #[test]
    fn a_mark_can_be_longer_than_the_image() {
        let limits = limits(20, 2);
        assert!(limits.allows(1, 0..4) && !limits.allows(1, 0..5));
    }
}
