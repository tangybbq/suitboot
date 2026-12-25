// SPDX-License-Identifier: Apache-2.0

//! A simulated system to run code on.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};

use simflash::{Board, Policy, SimFlash, Unstable};
use suitboot::flash::{Error, Flash};
use suitboot::layout::Slot;

use crate::config::Config;
use crate::image::Image;
use crate::trace::{Operation, Trace, Traced};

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

    /// Put an image in a slot, starting at `page`, as a programmer would. The
    /// rest of its last page becomes blank.
    pub fn load(&mut self, slot: Slot, page: u32, image: &Image) {
        let page_size = self.config.page_size();
        let pages = image.data().len().div_ceil(page_size as usize);
        let data = image.pages(pages).concat();
        assert!(
            page * page_size + data.len() as u32 <= slot.size(),
            "the image does not fit"
        );
        self.devices[slot.device()]
            .flash_mut()
            .load(slot.offset() + page * page_size, &data);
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
