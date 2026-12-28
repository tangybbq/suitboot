// SPDX-License-Identifier: Apache-2.0

//! A simulated system to run code on.

use std::any::Any;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};

use simflash::{Board, Policy, SimFlash, Unstable};
use suitboot::flash::{Error, Flash};
use suitboot::layout::Slot;

use crate::config::Config;
use crate::image::Image;
use crate::trace::{Operation, Trace, Traced};
use crate::trust::Start;

/// The devices of a configuration, on one board.
///
/// Violations are always recorded, as code in C cannot panic. [`Machine::run`]
/// reports them once the code has returned.
#[derive(Debug)]
pub struct Machine {
    config: Config,
    board: Board,
    devices: Vec<Traced>,
    trace: Trace,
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
        let devices = config
            .devices()
            .iter()
            .enumerate()
            .map(|(index, params)| {
                let flash = SimFlash::new(params.clone(), &board);
                Traced::new(flash, &board, index, &trace)
            })
            .collect();
        Machine {
            config: config.clone(),
            board,
            devices,
            trace,
        }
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

fn panic_message(panic: &(dyn Any + Send)) -> &str {
    if let Some(message) = panic.downcast_ref::<String>() {
        message
    } else if let Some(message) = panic.downcast_ref::<&str>() {
        message
    } else {
        "unknown"
    }
}
