// SPDX-License-Identifier: Apache-2.0

//! A simulated system, and what its application does.

use sim::{Config, Implementation, Machine, RustCode};
use simflash::{Params, Unstable};
use suitboot::flash::{Error, Flash};
use suitboot::front_end::TrustAnchor;

/// A configuration, and the keys that the bootloader has.
pub struct System {
    pub config: Config,
    pub anchors: Vec<TrustAnchor>,
    /// The size of the largest image.
    pub largest: u32,
    /// Where the trailer starts in the upgrade slot.
    pub trailer: u32,
    buffer: u32,
}

impl System {
    pub fn new(config: Config, anchors: Vec<TrustAnchor>) -> Self {
        let mut machine = Machine::new(&config, 0, Unstable::Varying);
        let (mut devices, slots) = (machine.devices(), config.slots());
        let trailers = RustCode.trailers(&mut devices, slots).unwrap();
        let trailer = trailers.upgrade;
        let buffer = RustCode.minimum_buffer(&mut devices, slots).unwrap();
        System {
            largest: config.largest_image(&trailers),
            trailer: slots.upgrade().size() - trailer.pages * config.page_size()
                + trailer.image_end.unwrap_or(0),
            buffer,
            config,
            anchors,
        }
    }

    fn buffer(&self) -> Vec<u8> {
        vec![0; self.buffer as usize]
    }

    /// Put an image in the primary slot, as a programmer would.
    pub fn load(&self, machine: &mut Machine, image: &[u8]) {
        let slot = self.config.slots().primary();
        let unit = self.config.devices()[slot.device()].write_size() as usize;
        let mut data = image.to_vec();
        data.resize(image.len().next_multiple_of(unit), 0xff);
        machine.load_bytes(slot, 0, &data);
    }

    /// Boot, and give where in the primary slot the image starts.
    pub fn boot(&self, machine: &mut Machine) -> Result<u32, Error> {
        let slots = self.config.slots();
        let start = RustCode.boot(
            &mut machine.devices(),
            slots,
            &self.anchors,
            &mut self.buffer(),
        )?;
        let start = start.expect("the Rust should always say what to start");
        assert_eq!(start.device(), slots.primary().device());
        Ok(start.offset() - slots.primary().offset())
    }

    /// Whether the primary slot has this image.
    pub fn has(&self, machine: &Machine, image: &[u8]) -> bool {
        let slot = self.config.slots().primary();
        machine.inspect(slot, 0, image.len() as u32).as_deref() == Ok(image)
    }

    pub fn clean_up(&self, machine: &mut Machine) -> Result<(), Error> {
        let slots = self.config.slots();
        RustCode.clean_up(&mut machine.devices(), slots, &mut self.buffer())
    }

    pub fn confirm(&self, machine: &mut Machine) -> Result<(), Error> {
        let slots = self.config.slots();
        RustCode.confirm(&mut machine.devices(), slots, &mut self.buffer())
    }

    /// Everything that the application does to ask for an image. The one that is
    /// running can have any size.
    pub fn upgrade(&self, machine: &mut Machine, image: &[u8]) -> Result<(), Error> {
        self.clean_up(machine)?;
        self.download(machine, image)?;
        let slots = self.config.slots();
        let count = self.largest.div_ceil(self.config.page_size());
        RustCode.request(&mut machine.devices(), slots, count, &mut self.buffer())
    }

    fn download(&self, machine: &mut Machine, image: &[u8]) -> Result<(), Error> {
        assert!(image.len() as u32 <= self.largest);
        let slot = self.config.slots().upgrade();
        let page_size = self.config.page_size();
        let flash: &mut dyn Flash = &mut *machine.devices()[slot.device()];
        let blank = flash.erased_value().unwrap_or(0xff);
        for start in (0..self.trailer).step_by(page_size as usize) {
            flash.erase(slot.offset() + start, page_size)?;
            let Some(rest) = image.get(start as usize..).filter(|rest| !rest.is_empty()) else {
                continue;
            };
            let mut page = rest[..rest.len().min(page_size as usize)].to_vec();
            page.resize(
                page.len().next_multiple_of(flash.write_size() as usize),
                blank,
            );
            flash.write(slot.offset() + start, &page)?;
        }
        Ok(())
    }
}

/// Pages that are smaller than the metadata, so that it is in several.
pub fn sectored() -> Config {
    Config::single("sectored, 64 byte pages", 64, 8, 6, 20)
}

pub fn paged() -> Config {
    Config::single("paged, 64 byte pages", 64, 64, 6, 22)
}

/// Pages that are smaller than a signature, on two devices with different write
/// sizes and erased values.
pub fn two_devices() -> Config {
    let params = |pages: u32, write_size| Params::new(pages * 32, 32, write_size).unwrap();
    Config::pair(
        "two devices, 32 byte pages",
        params(12, 16).with_erased_value(0),
        params(40, 8).with_ecc(true),
    )
}

/// The second device needs no erase.
pub fn no_erase() -> Config {
    Config::pair(
        "sectored, then no erase",
        Params::new(6 * 128, 128, 8).unwrap(),
        Params::without_erase(16 * 128, 128, 4).unwrap(),
    )
}

/// Pages of a realistic size.
pub fn large() -> Config {
    Config::single("sectored, 4 KB pages", 4096, 8, 4, 8)
}

pub fn configs() -> Vec<Config> {
    vec![sectored(), paged(), two_devices(), no_erase(), large()]
}
