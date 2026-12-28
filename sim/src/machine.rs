// SPDX-License-Identifier: Apache-2.0

//! A simulated system to run code on.

use std::any::Any;
use std::collections::BTreeSet;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};

use simflash::{Board, Policy, SimFlash, Unstable};
use suitboot::flash::{Error, Flash};
use suitboot::layout::Slot;

use crate::config::Config;
use crate::image::Image;
use crate::implementation::Implementation;
#[cfg(not(feature = "rollback-counter"))]
use crate::record::record;
#[cfg(feature = "rollback-counter")]
use crate::record::record_with_counter;
use crate::record::{Calls, Fault};
use crate::trace::{Counter, Limits, Operation, ReadLimits, Trace, Traced};
use crate::trust::{Start, TrustAnchor};

/// The devices of a configuration, on one board.
///
/// Violations are always recorded, as code in C cannot panic. [`Machine::run`]
/// reports them once the code has returned. The same goes for reads that go
/// [too far](Machine::limit_reads).
#[derive(Debug)]
pub struct Machine {
    config: Config,
    board: Board,
    devices: Vec<Traced>,
    counter: Counter,
    trace: Trace,
    limits: ReadLimits,
}

impl Machine {
    /// A machine with new flash. `seed` decides what interrupted flash reads
    /// as, and what flash that needs no erase has in it at first.
    pub fn new(config: &Config, seed: u64, unstable: Unstable) -> Self {
        let policy = Policy::Record {
            calls_after_loss: 100,
        };
        let board = Board::new(seed, unstable, policy);
        let trace = Trace::default();
        let limits = ReadLimits::default();
        let devices = config
            .devices()
            .iter()
            .enumerate()
            .map(|(index, params)| {
                let flash = SimFlash::new(params.clone(), &board);
                Traced::new(flash, &board, index, &trace, &limits)
            })
            .collect();
        Machine {
            config: config.clone(),
            counter: Counter::new(&board, &trace),
            board,
            devices,
            trace,
            limits,
        }
    }

    /// From now on, check that no read goes past the end of an image. The primary slot
    /// has one of `old` bytes, and the upgrade slot has one of `new` bytes at its
    /// start. The trailer starts at `trailer` in that slot, and can always be read.
    ///
    /// Asking whether flash looks erased is not a read. If the marks are in blank
    /// units, "closed" would be at the start of the upgrade slot, so what is there can
    /// be read even if the new image is shorter than a mark.
    ///
    /// A read that goes too far is a failure of [`run`](Self::run). If the code was not
    /// run like that, it is a panic when the machine is dropped.
    pub fn limit_reads(&mut self, trailer: u32, old: u32, new: u32) {
        let slots = *self.config.slots();
        let device = &self.config.devices()[slots.upgrade().device()];
        let write_size = device.write_size();
        let is_sectored = device.erased_value().is_some() && write_size < self.config.page_size();
        self.limits.set(Some(Limits {
            slots,
            page_size: self.config.page_size(),
            trailer,
            mark: if is_sectored {
                16u32.next_multiple_of(write_size)
            } else {
                0
            },
            old,
            new,
            is_installed: false,
            changed: BTreeSet::new(),
        }));
    }

    /// The new image is all there in the primary slot, and runs. It may write past its
    /// end, so a revert must not read what the old image had there.
    ///
    /// This is not so if the image is being confirmed. A loss then can make the install
    /// look as if it had not been tested, and that is resumed. It reads the primary slot
    /// as far as the old image went, to find that it has been replaced.
    pub fn limit_reads_after_test(&mut self) {
        self.limits.installed();
    }

    /// Say that a page of a slot was put there as part of an upgrade, so that it can have
    /// a page of either image.
    pub fn allow_either_image(&mut self, slot: Slot, page: u32) {
        let start = slot.offset() + page * self.config.page_size();
        self.limits.change(slot.device(), &(start..start + 1));
    }

    /// Allow every read again, if it is no longer known what the slots have.
    pub fn allow_all_reads(&mut self) {
        self.limits.set(None);
    }

    /// The configuration of the machine.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// The board, for the state of the power supply.
    pub fn board(&self) -> &Board {
        &self.board
    }

    /// The devices, for the code under test.
    pub fn devices(&mut self) -> Vec<&mut dyn Flash> {
        self.devices
            .iter_mut()
            .map(|flash| flash as &mut dyn Flash)
            .collect()
    }

    /// The security counter of the device. It is 0 at first. Only one level of rollback
    /// protection uses it.
    pub fn counter(&self) -> &Counter {
        &self.counter
    }

    /// Run the bootloader, with the security counter if it uses that.
    pub fn boot(
        &mut self,
        code: &dyn Implementation,
        accepted: &[TrustAnchor],
        buffer: &mut [u8],
    ) -> Result<Start, Error> {
        let slots = *self.config.slots();
        #[cfg(not(feature = "rollback-counter"))]
        return code.boot(&mut self.devices(), &slots, accepted, buffer);
        #[cfg(feature = "rollback-counter")]
        {
            let mut counter = self.counter.clone();
            code.boot_with_counter(&mut self.devices(), &slots, accepted, &mut counter, buffer)
        }
    }

    /// The same, and give the calls that it made. One of them can fail, but not one to
    /// the security counter.
    pub fn record_boot(
        &mut self,
        code: &dyn Implementation,
        accepted: &[TrustAnchor],
        buffer: &mut [u8],
        fault: Fault,
    ) -> (Result<Start, Error>, Calls) {
        let slots = *self.config.slots();
        #[cfg(not(feature = "rollback-counter"))]
        return record(self.devices(), fault, |devices| {
            code.boot(devices, &slots, accepted, buffer)
        });
        #[cfg(feature = "rollback-counter")]
        {
            let mut counter = self.counter.clone();
            record_with_counter(self.devices(), &mut counter, fault, |devices, counter| {
                code.boot_with_counter(devices, &slots, accepted, counter, buffer)
            })
        }
    }

    /// Put an image in a slot, starting at `page`, as a programmer would.
    ///
    /// This only writes the units that the image covers, as the rest of its
    /// last page may be part of the trailer. If the image ends within a unit,
    /// the rest of that unit becomes blank.
    pub fn load(&mut self, slot: Slot, page: u32, image: &Image) {
        let start = page * self.config.page_size();
        let flash = self.devices[slot.device()].flash_mut();
        let mut data = image.data().to_vec();
        let padded = data.len().next_multiple_of(flash.write_size() as usize);
        data.resize(padded, flash.erased_value().unwrap_or(0));
        self.load_bytes(slot, start, &data);
    }

    /// Put data in a slot, with an offset and size that are aligned to its write
    /// size. What was there does not matter.
    pub fn load_bytes(&mut self, slot: Slot, offset: u32, data: &[u8]) {
        assert!(
            offset + data.len() as u32 <= slot.size(),
            "the data does not fit"
        );
        let flash = self.devices[slot.device()].flash_mut();
        flash.load(slot.offset() + offset, data);
    }

    /// Change one byte of a slot behind the back of the code under test, by
    /// inverting the bits that are set in `bits`.
    pub fn corrupt(&mut self, slot: Slot, offset: u32, bits: u8) {
        let flash = self.devices[slot.device()].flash_mut();
        let write_size = flash.write_size();
        let within = offset % write_size;
        let start = slot.offset() + offset - within;
        let mut unit = flash
            .inspect(start, write_size)
            .expect("the flash should be readable");
        unit[within as usize] ^= bits;
        flash.load(start, &unit);
    }

    /// Give the unit at `offset` in a slot bad ECC. The device has to have ECC.
    pub fn damage(&mut self, slot: Slot, offset: u32) {
        let flash = self.devices[slot.device()].flash_mut();
        let offset = offset - offset % flash.write_size();
        flash.damage(slot.offset() + offset);
    }

    /// Give part of a slot bad ECC, in whole units. The device has to have ECC.
    pub fn damage_range(&mut self, slot: Slot, range: Range<u32>) {
        let flash = self.devices[slot.device()].flash_mut();
        flash.damage_range(slot.offset() + range.start, range.end - range.start);
    }

    /// Make part of a slot erased, in whole units. Its device has to need an erase.
    pub fn load_erased(&mut self, slot: Slot, range: Range<u32>) {
        let flash = self.devices[slot.device()].flash_mut();
        flash.load_erased(slot.offset() + range.start, range.end - range.start);
    }

    /// Put data in a slot that is unstable, though it still reads right. See
    /// [`SimFlash::load_unstable`].
    pub fn load_unstable(&mut self, slot: Slot, offset: u32, data: &[u8]) {
        let flash = self.devices[slot.device()].flash_mut();
        flash.load_unstable(slot.offset() + offset, data);
    }

    /// Whether part of a slot, in whole units, looks erased to the current boot.
    pub fn inspect_erased(&self, slot: Slot, offset: u32, len: u32) -> bool {
        let flash = self.devices[slot.device()].flash();
        flash.inspect_erased(slot.offset() + offset, len)
    }

    /// Part of a slot, as the current boot sees it. This fails if it has bad
    /// ECC, or is erased and cannot be read like that.
    pub fn inspect(&self, slot: Slot, offset: u32, len: u32) -> Result<Vec<u8>, Error> {
        let flash = self.devices[slot.device()].flash();
        flash.inspect(slot.offset() + offset, len)
    }

    /// Check that a slot holds an image, starting at `page`.
    pub fn check_image(&self, slot: Slot, page: u32, image: &Image) -> Result<(), String> {
        let page_size = self.config.page_size();
        let start = slot.offset() + page * page_size;
        let flash = self.devices[slot.device()].flash();
        for (data, offset) in image
            .data()
            .chunks(page_size as usize)
            .zip((start..).step_by(page_size as usize))
        {
            if flash.inspect(offset, data.len() as u32).as_deref() != Ok(data) {
                return Err(format!(
                    "wrong contents in device {} at {offset:#x}",
                    slot.device()
                ));
            }
        }
        Ok(())
    }

    /// Check what the bootloader gave to start. It has to be one of `accepted`,
    /// which is all there in the primary slot. More than one can be, if one
    /// starts with another.
    pub fn check_start(&self, start: &Start, accepted: &[Image]) -> Result<(), String> {
        let slot = self.config.slots().primary();
        let is_started = |image: &Image| {
            start.device() == slot.device()
                && start.offset() == slot.offset() + image.start()
                && self.check_image(slot, 0, image).is_ok()
        };
        if !accepted.iter().any(is_started) {
            return Err(format!("{start:?} is not an accepted image"));
        }
        Ok(())
    }

    /// Check that no flash is unstable, even if it reads correctly.
    pub fn check_stable(&self) -> Result<(), String> {
        for (index, device) in self.devices.iter().enumerate() {
            let ranges = device.flash().unstable_ranges();
            if !ranges.is_empty() {
                return Err(format!("device {index} is still unstable at {ranges:#x?}"));
            }
        }
        Ok(())
    }

    /// Check that no flash in part of a slot is unstable.
    pub fn check_stable_in(&self, slot: Slot, range: Range<u32>) -> Result<(), String> {
        let (start, end) = (slot.offset() + range.start, slot.offset() + range.end);
        let ranges = self.devices[slot.device()].flash().unstable_ranges();
        if ranges.iter().any(|at| at.start < end && start < at.end) {
            return Err(format!(
                "{start:#x}..{end:#x} in device {} is still unstable at {ranges:#x?}",
                slot.device()
            ));
        }
        Ok(())
    }

    /// Start a boot in which power is lost after `limit` points, and run
    /// `code` in it. The outer error is something that must never happen: a
    /// violation, or a panic.
    pub fn run(
        &mut self,
        limit: Option<u64>,
        code: impl FnOnce(&mut Machine) -> Result<(), Error>,
    ) -> Result<Result<(), Error>, String> {
        self.trace.clear();
        self.board.restart(limit);
        // The machine is not used again after a panic, other than to look at
        // what was recorded.
        let result = catch_unwind(AssertUnwindSafe(|| code(self)));
        if let Some(violation) = self.board.first_violation() {
            return Err(format!("flash violation: {violation}"));
        }
        if let Some(excess) = self.limits.excess() {
            return Err(excess);
        }
        result.map_err(|panic| format!("panic: {}", panic_message(&*panic)))
    }

    /// Allow the device of the upgrade slot to run out of rewrites in a part of it.
    /// See [`SimFlash::set_expendable`].
    pub fn set_expendable(&mut self, range: Range<u32>) {
        let device = self.config.slots().upgrade().device();
        self.devices[device].flash_mut().set_expendable(range);
    }

    /// How often a device ran out of rewrites where that is allowed.
    pub fn exhausted(&self) -> u32 {
        self.devices
            .iter()
            .map(|device| device.flash().exhausted())
            .sum()
    }

    /// The operations since the last restart.
    pub(crate) fn take_trace(&self) -> Vec<Operation> {
        self.trace.take()
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        // Tests need not use `run`, and must not miss this.
        if let Some(excess) = self.limits.excess()
            && !std::thread::panicking()
        {
            panic!("{excess}");
        }
    }
}

fn panic_message(panic: &(dyn Any + Send)) -> &str {
    if let Some(message) = panic.downcast_ref::<String>() {
        message
    } else if let Some(message) = panic.downcast_ref::<&str>() {
        message
    } else {
        "unknown"
    }
}
