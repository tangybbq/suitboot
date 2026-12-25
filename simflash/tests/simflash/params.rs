// SPDX-License-Identifier: Apache-2.0

//! Validation of parameters, and how they reach the flash interface.

use simflash::{Params, ParamsError, SimFlash};
use suitboot::flash::Flash;

use crate::common::board;

const KB: u32 = 1024;

#[test]
fn rewrite_limit_depends_on_the_kind_of_device() {
    assert_eq!(Params::new(8192, 4096, 8).unwrap().rewrite_limit(), Some(1));
    assert_eq!(
        Params::new(8192, 512, 512).unwrap().rewrite_limit(),
        Some(0)
    );
}

#[test]
fn rejects_bad_geometry() {
    for (size, erase, write, error) in [
        (0, 4096, 8, ParamsError::Zero),
        (8192, 0, 8, ParamsError::Zero),
        (8192, 4096, 0, ParamsError::Zero),
        (8192, 4096, 24, ParamsError::WriteSize),
        (8192, 4096, 8192, ParamsError::WriteSize),
        (6144, 4096, 8, ParamsError::Size),
        (2048, 4096, 8, ParamsError::Size),
    ] {
        assert_eq!(
            Params::new(size, erase, write),
            Err(error),
            "{size} {erase} {write}"
        );
    }
}

#[test]
fn presents_sectors_as_the_largest() {
    // The largest sector may come last, first, or in the middle.
    for sectors in [
        &[16 * KB, 16 * KB, 16 * KB, 16 * KB, 64 * KB, 128 * KB][..],
        &[128 * KB, 64 * KB, 32 * KB, 32 * KB],
        &[64 * KB, 64 * KB, 128 * KB, 64 * KB, 64 * KB],
    ] {
        let params = Params::from_sectors(sectors, 8).unwrap();
        assert_eq!(params.erase_size(), 128 * KB);
        assert_eq!(params.size(), sectors.iter().sum::<u32>());
        assert_eq!(params.write_size(), 8);
        assert_eq!(params.rewrite_limit(), Some(1));
    }
}

#[test]
fn rejects_sectors_that_are_not_uniform() {
    for (sectors, write, error) in [
        (&[][..], 8, ParamsError::Zero),
        (&[4096, 0], 8, ParamsError::Zero),
        (&[4096], 0, ParamsError::Zero),
        // A sector crosses a multiple of the largest size.
        (&[4096, 8192, 4096], 8, ParamsError::Sectors),
        (&[4096, 2048, 4096, 2048, 4096], 8, ParamsError::Sectors),
        // The last unit is incomplete.
        (&[8192, 4096], 8, ParamsError::Sectors),
        // The write size divides the largest sector, but not all of them.
        (&[4096, 4096, 8192], 8192, ParamsError::WriteSize),
        (&[1 << 31, 1 << 31], 8, ParamsError::TooLarge),
    ] {
        assert_eq!(
            Params::from_sectors(sectors, write),
            Err(error),
            "{sectors:?} {write}"
        );
    }
}

#[test]
fn queries_give_the_parameters() {
    let params = Params::new(8192, 4096, 8)
        .unwrap()
        .with_erased_value(0)
        .with_ecc(true)
        .with_rewrite_limit(5);
    assert_eq!(params.rewrite_limit(), Some(5));
    let flash = SimFlash::new(params, &board(1));
    let flash: &dyn Flash = &flash;
    assert_eq!(flash.size(), 8192);
    assert_eq!(flash.erase_size(), 4096);
    assert_eq!(flash.write_size(), 8);
    assert_eq!(flash.erased_value(), Some(0));
    assert!(flash.has_ecc());

    let plain = SimFlash::new(Params::new(8192, 4096, 8).unwrap(), &board(1));
    assert_eq!(plain.erased_value(), Some(0xff));
    assert!(!plain.has_ecc());
}
