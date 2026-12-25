// SPDX-License-Identifier: Apache-2.0

//! The configurations, and the size of the images that fit in them.

use sim::{Config, Trailer, Trailers};

fn shared(end: u32) -> Trailer {
    Trailer {
        pages: 1,
        image_end: Some(end),
    }
}

fn separate(pages: u32) -> Trailer {
    Trailer {
        pages,
        image_end: None,
    }
}

#[test]
fn largest_image_leaves_room_for_the_swap() {
    for (primary_pages, upgrade_pages, primary, upgrade, expected) in [
        // The upgrade slot needs one more page.
        (5, 6, separate(0), separate(1), 400),
        (5, 7, separate(0), separate(1), 500),
        (5, 9, separate(0), separate(1), 500),
        (5, 7, separate(0), separate(3), 300),
        // The image can end in the page that has the trailer.
        (3, 3, separate(0), shared(40), 140),
        (3, 4, separate(0), shared(40), 240),
        (3, 5, separate(0), shared(40), 300),
        (1, 2, separate(0), shared(90), 90),
        // Nothing here depends on the primary slot having no trailer.
        (6, 9, separate(1), separate(1), 500),
        (3, 5, shared(60), shared(40), 260),
        // There is no room at all.
        (3, 3, separate(0), separate(2), 0),
        (3, 3, separate(0), separate(5), 0),
    ] {
        let config = Config::single("test", 100, 10, primary_pages, upgrade_pages);
        let trailers = Trailers { primary, upgrade };
        assert_eq!(config.largest_image(&trailers), expected, "{trailers:?}");
    }
}

#[test]
fn covers_each_kind_of_device() {
    let all = Config::all();
    let any = |test: &dyn Fn(&Config) -> bool| assert!(all.iter().any(test));
    let device = |test: fn(&simflash::Params) -> bool| any(&|c| c.devices().iter().any(test));
    device(|p| p.erased_value() == Some(0) && p.has_ecc());
    device(|p| p.erased_value() == Some(0) && !p.has_ecc());
    device(|p| p.erased_value() == Some(0xff) && p.has_ecc());
    device(|p| p.erased_value().is_none() && p.has_ecc());
    device(|p| p.erased_value().is_none() && !p.has_ecc());
    device(|p| p.erase_size() == 512 && p.write_size() == 512);
    any(&|c| c.devices().len() == 2 && c.devices()[0].write_size() != c.devices()[1].write_size());
    any(&|c| c.slots().primary().size() < c.slots().upgrade().size());
    any(&|c| c.slots().primary().size() > c.slots().upgrade().size());
    // One that needs no erase, with one that does, either way around.
    for index in 0..2 {
        any(&|c| {
            c.devices().len() == 2
                && c.devices()[index].erased_value().is_none()
                && c.devices()[1 - index].erased_value().is_some()
        });
    }
}

#[test]
fn describes_everything() {
    let text = Config::tiny_paged().to_string();
    for part in [
        "tiny paged",
        "size 0x110",
        "erase 16",
        "write 16",
        "Some(ff)",
        "no ECC",
        "rewrite limit Some(0)",
        "upgrade: device 0, offset 0x40, size 0xd0",
    ] {
        assert!(text.contains(part), "{part:?} is not in {text:?}");
    }
}
