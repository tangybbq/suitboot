// SPDX-License-Identifier: Apache-2.0

//! Whether the bootloader accepts an image, where it has to be the only thing that
//! decides that.

use sim::{Machine, RustCode};
use simflash::Unstable;
use suitboot::flash::Error;

use crate::image::{Key, body, swap_image};
use crate::system::{Code, System};

/// A system that trusts one key, for tests that boot on both.
pub fn system(config: sim::Config) -> System {
    system_on(&RustCode, config)
}

/// The same, for tests that use one implementation at a time.
pub fn system_on(code: Code, config: sim::Config) -> System {
    System::new(code, config, vec![Key::new(1).anchor()])
}

/// Where a system starts any image.
fn start_of(system: &System) -> u32 {
    system.anchors[0].header_size
}

/// Whether an image in the primary slot starts. If not, the image has to be the
/// reason. The upgrade slot is blank.
pub fn starts(system: &System, image: &[u8]) -> bool {
    let (machine, result) = system.boot_both(false, || {
        let mut machine = Machine::new(&system.config, 1, Unstable::Varying);
        system.load(&mut machine, image);
        machine
    });
    assert_eq!(machine.board().points(), 0, "something was written");
    match result {
        Ok(start) => {
            assert_eq!(start, start_of(system));
            true
        }
        Err(Error::NotAuthenticated | Error::ImageBounds | Error::CommandRefused) => false,
        Err(error) => panic!("unexpected {error:?}"),
    }
}

/// Whether an image is installed over a good one. If not, that one is started, and
/// the application can then clean up.
pub fn installs(system: &System, image: &[u8]) -> bool {
    let old = swap_image(&body(9, 30), &Key::new(1));
    installs_over(system, &old, image)
}

/// The same, over this one.
pub fn installs_over(system: &System, old: &[u8], image: &[u8]) -> bool {
    let (mut machine, start) = system.boot_both(true, || {
        let mut machine = Machine::new(&system.config, 1, Unstable::Varying);
        system.load(&mut machine, old);
        system.upgrade(&mut machine, image).unwrap();
        machine
    });
    assert_eq!(start, Ok(start_of(system)));
    // One that was cut off can be the start of the old one.
    let is_installed = !system.has(&machine, old);
    assert!(!is_installed || system.has(&machine, image));
    assert_eq!(system.clean_up(&mut machine).is_ok(), !is_installed);
    is_installed
}

/// Check that an image is refused in both slots, on this configuration.
pub fn assert_refused(system: &System, image: &[u8], what: &str) {
    assert!(!starts(system, image), "{what}: started");
    assert!(!installs(system, image), "{what}: installed");
}

/// Check that an image is accepted in both slots.
pub fn assert_accepted(system: &System, image: &[u8], what: &str) {
    assert!(starts(system, image), "{what}: not started");
    assert!(installs(system, image), "{what}: not installed");
}
