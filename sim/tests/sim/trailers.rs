// SPDX-License-Identifier: Apache-2.0

//! The query for the space that the trailers take.
//!
//! The sizes behind it are private to the implementations, so the tests in
//! `suitboot` check the results in detail. Here C has to give the same ones.

use sim::{CCode, Config, Implementation, Machine, RustCode, Slots, Trailer, Trailers};
use simflash::Unstable;
use suitboot::flash::{Error, Flash};
use suitboot::layout::Slot;

/// Ask both implementations, which have to agree. They also have to agree on
/// the smallest buffer.
fn query(devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<Trailers, Error> {
    let trailers = RustCode.trailers(devices, slots);
    assert_eq!(CCode.trailers(devices, slots), trailers, "{slots:?}");
    let buffer = RustCode.minimum_buffer(devices, slots);
    assert_eq!(CCode.minimum_buffer(devices, slots), buffer, "{slots:?}");
    trailers
}

fn query_config(config: &Config) -> Trailers {
    let mut machine = Machine::new(config, 1, Unstable::Varying);
    query(&mut machine.devices(), config.slots()).unwrap_or_else(|error| {
        panic!("{error:?}: {config}");
    })
}

#[test]
fn every_configuration_has_room() {
    let (mut shared, mut separate) = (0, 0);
    for config in Config::all() {
        let trailers = query_config(&config);
        let none = Trailer {
            pages: 0,
            image_end: None,
        };
        assert_eq!(trailers.primary, none, "{config}");

        let slot = config.slots().upgrade();
        let params = &config.devices()[slot.device()];
        let page_size = params.erase_size();
        let trailer = trailers.upgrade;
        assert!(trailer.pages >= 1, "{config}");
        assert!(trailer.pages * page_size < slot.size(), "{config}");
        if let Some(end) = trailer.image_end {
            assert!(params.write_size() < page_size && params.erased_value().is_some());
            assert!(end > 0 && end < page_size, "{config}");
            assert!(end.is_multiple_of(params.write_size()), "{config}");
            shared += 1;
        } else {
            separate += 1;
        }

        let largest = config.largest_image(&trailers);
        println!("{config}: {trailer:?}, largest image {largest}");
        // The exhaustive tests use images of two pages on the tiny ones.
        let least = if page_size <= 32 { 2 * page_size } else { 1 };
        assert!(largest >= least, "{config}");
    }
    assert!(shared > 0 && separate > 0);
}

/// The smallest arrangements that work, for images of up to one sector and up
/// to two.
#[test]
fn small_devices_lose_little_of_a_sector() {
    let sector = 128 * 1024;
    for write_size in [1, 8, 32] {
        for (primary, upgrade) in [(1, 2), (2, 3)] {
            let config = Config::single("test", sector, write_size, primary, upgrade);
            let largest = config.largest_image(&query_config(&config));
            let sectors = primary * sector;
            assert!(largest < sectors && largest > sectors - 1024, "{largest}");
        }
    }
}

/// A device that only has parameters, so that it can be of any size.
#[derive(Clone, Copy, Debug)]
struct Shape {
    size: u32,
    erase_size: u32,
    write_size: u32,
    needs_erase: bool,
}

impl Flash for Shape {
    fn size(&self) -> u32 {
        self.size
    }

    fn erase_size(&self) -> u32 {
        self.erase_size
    }

    fn write_size(&self) -> u32 {
        self.write_size
    }

    fn erased_value(&self) -> Option<u8> {
        self.needs_erase.then_some(0xff)
    }

    fn has_ecc(&self) -> bool {
        false
    }

    fn can_read_erased(&self) -> bool {
        true
    }

    fn read(&self, _offset: u32, _buf: &mut [u8]) -> Result<(), Error> {
        Err(Error::Device)
    }

    fn read_unstable(&self, _offset: u32, _buf: &mut [u8]) -> Result<(), Error> {
        Err(Error::Device)
    }

    fn write(&mut self, _offset: u32, _data: &[u8]) -> Result<(), Error> {
        Err(Error::Device)
    }

    fn erase(&mut self, _offset: u32, _len: u32) -> Result<(), Error> {
        Err(Error::Device)
    }
}

/// Every pair of devices with one of these write sizes, each with and without
/// an erase.
#[test]
fn both_agree_on_every_geometry() {
    let mut results = [0; 4];
    for page_size in [
        1,
        2,
        3,
        8,
        16,
        32,
        48,
        512,
        4096,
        128 * 1024,
        1 << 28,
        1 << 30,
        1 << 31,
        u32::MAX - 15,
        u32::MAX,
    ] {
        let most = u32::MAX / page_size;
        let mut kinds = Vec::new();
        for write_size in [1, 8, 16, 32, page_size / 2, page_size] {
            if write_size != 0 && page_size.is_multiple_of(write_size) {
                kinds.extend([(write_size, true), (write_size, false)]);
            }
        }
        let counts = (1..=45).chain([100, 1000, most / 2, most - 1, most]);
        let counts: Vec<u32> = counts.filter(|count| (1..=most).contains(count)).collect();
        for &(primary, upgrade) in &pairs(&counts) {
            let slots = Slots::new(
                Slot::new(0, 0, primary * page_size),
                Slot::new(1, 0, upgrade * page_size),
            );
            for &(primary_kind, upgrade_kind) in &pairs(&kinds) {
                let shape = |pages, (write_size, needs_erase)| Shape {
                    size: pages * page_size,
                    erase_size: page_size,
                    write_size,
                    needs_erase,
                };
                let mut primary = shape(primary, primary_kind);
                let mut upgrade = shape(upgrade, upgrade_kind);
                let result = match query(&mut [&mut primary, &mut upgrade], &slots) {
                    Ok(trailers) if trailers.upgrade.image_end.is_some() => 0,
                    Ok(_) => 1,
                    Err(Error::SlotTooSmall) => 2,
                    Err(_) => 3,
                };
                results[result] += 1;
            }
        }
    }
    assert!(results[..3].iter().all(|&count| count > 1000));
    assert_eq!(results[3], 0);
}

/// Every pair of values from a list.
fn pairs<T: Copy>(values: &[T]) -> Vec<(T, T)> {
    values
        .iter()
        .flat_map(|&first| values.iter().map(move |&second| (first, second)))
        .collect()
}
