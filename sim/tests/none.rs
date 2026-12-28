// SPDX-License-Identifier: Apache-2.0

//! That a library without an image format starts nothing. To run this:
//!
//! ```text
//! cargo test -p sim --no-default-features
//! ```

#![cfg(not(any(
    feature = "front-end-test",
    feature = "front-end-mcuboot",
    feature = "front-end-suit"
)))]

use sim::{CCode, Config, Image, Implementation, Machine, RustCode};
use simflash::Unstable;
use suitboot::flash::Error;

/// With a request, and without one. Nothing is written either.
#[test]
fn nothing_is_accepted() {
    let both: [&dyn Implementation; 2] = [&RustCode, &CCode];
    for code in both {
        for config in Config::all() {
            let slots = config.slots();
            let mut machine = Machine::new(&config, 1, Unstable::Varying);
            let buffer = code.minimum_buffer(&mut machine.devices(), slots);
            let buffer = &mut vec![0; buffer.unwrap() as usize];
            let trailers = code.trailers(&mut machine.devices(), slots).unwrap();
            let largest = config.largest_image(&trailers);
            let image = |page| Image::new(&config, 1, page).truncated(largest);
            machine.load(slots.primary(), 0, &image("a"));
            code.clean_up(&mut machine.devices(), slots, buffer)
                .unwrap();
            machine.load(slots.upgrade(), 0, &image("b"));
            for is_requested in [false, true] {
                if is_requested {
                    code.request(&mut machine.devices(), slots, buffer).unwrap();
                }
                let result = machine.run(None, |machine| {
                    code.boot(&mut machine.devices(), slots, &[], buffer)
                        .map(|_| ())
                });
                assert_eq!(result, Ok(Err(Error::NotAuthenticated)), "{config}");
                assert_eq!(machine.board().points(), 0, "{config}");
            }
        }
    }
}
