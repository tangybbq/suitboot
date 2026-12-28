// SPDX-License-Identifier: Apache-2.0

//! Images that suitsign made. `data/README.md` says how.

use crate::check::{installs, starts, system};
use crate::configs;
use crate::image::{HEADER, Item, Key, Manifest, image_match, set_index, signed};

const SWAP: &[u8] = include_bytes!("data/swap.bin");
const FETCH: &[u8] = include_bytes!("data/fetch.bin");
const BOOT_ONLY: &[u8] = include_bytes!("data/boot-only.bin");

/// What `seq 100 124` prints.
fn firmware() -> Vec<u8> {
    let lines = (100..=124).map(|number| format!("{number}\n"));
    lines.collect::<String>().into_bytes()
}

#[test]
fn the_tests_build_the_same_images() {
    let (key, body) = (Key::new(1), firmware());
    let swap = Manifest::swap(&body);
    assert_eq!(signed(&body, &swap, &key), SWAP);
    assert_eq!(signed(&body, &Manifest::boot_only(&body), &key), BOOT_ONLY);

    let mut fetch = swap;
    let uri = b"coap://example.com/fw";
    // Text is like bytes, but with another type.
    let mut text = Item::Bytes(uri.to_vec()).encode();
    text[0] |= 0x20;
    let parameters = Item::Map(vec![Item::Uint(21), Item::Raw(text)]);
    fetch.payload_fetch = Some(
        [
            set_index(1),
            vec![Item::Uint(20), parameters, Item::Uint(21), Item::Uint(2)],
            image_match(),
        ]
        .concat(),
    );
    assert_eq!(signed(&body, &fetch, &key), FETCH);
    assert_eq!(&SWAP[HEADER as usize..][..body.len()], body);
}

#[test]
fn they_start_and_those_that_say_how_are_installed() {
    for config in configs() {
        let system = system(config);
        for (image, can_install) in [(SWAP, true), (FETCH, true), (BOOT_ONLY, false)] {
            assert!(starts(&system, image), "{}", system.config);
            assert_eq!(installs(&system, image), can_install, "{}", system.config);
        }
    }
}
