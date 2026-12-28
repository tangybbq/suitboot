// SPDX-License-Identifier: Apache-2.0

//! A simulated system, and what its application does.

use sim::{CCode, Config, Implementation, Machine, RustCode, Start, TrustAnchor};
use simflash::{Params, Unstable};
use suitboot::flash::{Error, Flash};

pub type Code = &'static dyn Implementation;

/// A configuration, and the keys that the bootloader has.
pub struct System {
    pub code: Code,
    pub config: Config,
    pub anchors: Vec<TrustAnchor>,
    /// The size of the largest image.
    pub largest: u32,
    /// Where the trailer starts in the upgrade slot.
    pub trailer: u32,
    /// The size of the buffer.
    pub buffer: u32,
}

impl System {
    pub fn new(code: Code, config: Config, anchors: Vec<TrustAnchor>) -> Self {
        let mut machine = Machine::new(&config, 0, Unstable::Varying);
        let (mut devices, slots) = (machine.devices(), config.slots());
        let trailers = code.trailers(&mut devices, slots).unwrap();
        let trailer = trailers.upgrade;
        let buffer = code.minimum_buffer(&mut devices, slots).unwrap();
        System {
            code,
            largest: config.largest_image(&trailers),
            trailer: slots.upgrade().size() - trailer.pages * config.page_size()
                + trailer.image_end.unwrap_or(0),
            buffer,
            config,
            anchors,
        }
    }

    pub fn buffer(&self) -> Vec<u8> {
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
        let start = machine.boot(self.code, &self.anchors, &mut self.buffer())?;
        Ok(self.offset(&start))
    }

    /// Where in the primary slot this is.
    pub fn offset(&self, start: &Start) -> u32 {
        let primary = self.config.slots().primary();
        assert_eq!(start.device(), primary.device());
        start.offset() - primary.offset()
    }

    /// The same, on devices that need not be those of a machine.
    #[cfg(not(feature = "rollback-counter"))]
    #[cfg_attr(not(feature = "front-end-suit"), allow(dead_code))]
    pub fn boot_on(&self, code: Code, devices: &mut [&mut dyn Flash]) -> Result<u32, Error> {
        let slots = self.config.slots();
        let start = code.boot(devices, slots, &self.anchors, &mut self.buffer())?;
        Ok(self.offset(&start))
    }

    /// Boot the same system on both implementations, check that they make the
    /// same calls to the flash, and give the result. If there is an upgrade, that
    /// depends on `C_UPGRADES` in `build.rs`.
    pub fn boot_both(
        &self,
        is_upgrade: bool,
        machine: impl Fn() -> Machine,
    ) -> (Machine, Result<u32, Error>) {
        let boot = |code: Code| {
            let mut machine = machine();
            let mut result = Err(Error::Device);
            let mut calls = Vec::new();
            let run = machine.run(None, |machine| {
                (result, calls) =
                    machine.record_boot(code, &self.anchors, &mut self.buffer(), None);
                Ok(())
            });
            assert_eq!(run, Ok(Ok(())), "{}", code.name());
            (machine, result, calls)
        };
        let (machine, result, calls) = boot(&RustCode);
        if cfg!(c_upgrades) || !is_upgrade {
            let (_, result_in_c, calls_in_c) = boot(&CCode);
            assert_eq!(result, result_in_c, "the results differ");
            assert!(!cfg!(c_upgrades) || calls == calls_in_c, "the calls differ");
        }
        (machine, result.map(|start| self.offset(&start)))
    }

    /// Whether the primary slot has this image.
    pub fn has(&self, machine: &Machine, image: &[u8]) -> bool {
        let slot = self.config.slots().primary();
        machine.inspect(slot, 0, image.len() as u32).as_deref() == Ok(image)
    }

    pub fn clean_up(&self, machine: &mut Machine) -> Result<(), Error> {
        let slots = self.config.slots();
        self.code
            .clean_up(&mut machine.devices(), slots, &mut self.buffer())
    }

    pub fn confirm(&self, machine: &mut Machine) -> Result<(), Error> {
        let slots = self.config.slots();
        self.code
            .confirm(&mut machine.devices(), slots, &mut self.buffer())
    }

    /// Everything that the application does to ask for an image. The one that is
    /// running can have any size.
    pub fn upgrade(&self, machine: &mut Machine, image: &[u8]) -> Result<(), Error> {
        self.clean_up(machine)?;
        self.download(machine, image)?;
        self.request(machine)
    }

    pub fn request(&self, machine: &mut Machine) -> Result<(), Error> {
        let slots = self.config.slots();
        self.code
            .request(&mut machine.devices(), slots, &mut self.buffer())
    }

    pub fn download(&self, machine: &mut Machine, image: &[u8]) -> Result<(), Error> {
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

pub const CONFIGS: usize = 5;

pub fn configs() -> [Config; CONFIGS] {
    [sectored(), paged(), two_devices(), no_erase(), large()]
}
