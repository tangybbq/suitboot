// SPDX-License-Identifier: Apache-2.0

//! Whole upgrades, driven the way that a system would drive them.
//!
//! These wait for the implementations. What they do is provisional, like the
//! operations that they use.

use sim::{
    CCode, Config, Image, Implementation, Machine, Rng, RustCode, Scenario, Search, random_pages,
};
use simflash::Unstable;
use suitboot::flash::{Error, Flash};
use suitboot::layout::Slot;

/// The images in one test.
struct Images {
    first: Image,
    second: Image,
    third: Image,
}

impl Images {
    /// Random images. The first and third are the largest that fits.
    fn new(config: &Config, implementation: &dyn Implementation, seed: u64) -> Self {
        let mut machine = Machine::new(config, 0, Unstable::Varying);
        let trailers = implementation
            .trailers(&mut machine.devices(), config.slots())
            .unwrap();
        let len = config.largest_image(&trailers);
        let most = len.div_ceil(config.page_size()) as usize;
        let mut rng = Rng::new(seed);
        let other = 1 + rng.below(most);
        let image = |seed, pages: &str| Image::new(config, seed, pages).truncated(len);
        // An image is recognized by its contents, so the old one must not
        // look like the new one.
        let (pages, first, second) = loop {
            let (first, second) = random_pages(&mut rng, most, other);
            let images = (image(seed, &first), image(seed, &second));
            if !images.0.data().starts_with(images.1.data()) {
                break (first, images.0, images.1);
            }
        };
        Images {
            first,
            second,
            // For the same reason, this starts with a page of its own.
            third: image(seed + 1, &format!("Z{}", &pages[1..])),
        }
    }
}

/// Write an image to the upgrade slot, as the application would when it
/// downloads one.
fn download(flash: &mut dyn Flash, slot: Slot, image: &Image) -> Result<(), Error> {
    let page_size = flash.erase_size();
    let count = image.data().len().div_ceil(page_size as usize);
    // The last page may have the start of the trailer in it, so only write as
    // far as the image goes.
    let len = image
        .data()
        .len()
        .next_multiple_of(flash.write_size() as usize);
    let data = &image.pages(count).concat()[..len];
    let offsets = (slot.offset() + page_size..).step_by(page_size as usize);
    for (page, offset) in data.chunks(page_size as usize).zip(offsets) {
        flash.erase(offset, page_size)?;
        let blank = page.iter().all(|&byte| Some(byte) == flash.erased_value());
        if flash.has_ecc() || !blank {
            flash.write(offset, page)?;
        }
    }
    Ok(())
}

/// Boot, and run whatever image is in the primary slot, until `run` says that
/// there is nothing left to do.
///
/// A loss can make the bootloader revert an image before it is confirmed. The
/// old one then has to ask again, so this can take a few boots.
fn operate(
    machine: &mut Machine,
    implementation: &dyn Implementation,
    run: impl Fn(&mut Machine) -> Result<bool, Error>,
) -> Result<(), Error> {
    let slots = *machine.config().slots();
    for _ in 0..8 {
        implementation.boot(&mut machine.devices(), &slots)?;
        if run(machine)? {
            // Leave the state as it is once the bootloader is satisfied.
            return implementation.boot(&mut machine.devices(), &slots);
        }
    }
    panic!("the upgrade never finished");
}

fn install_and_confirm<'a>(
    config: &Config,
    implementation: &'a dyn Implementation,
    images: &'a Images,
    name: String,
) -> Scenario<'a> {
    let slots = *config.slots();
    let Images { first, second, .. } = images;
    Scenario::new(
        name,
        config,
        move |machine| {
            machine.load(slots.primary(), 0, first);
            machine.load(slots.upgrade(), 1, second);
        },
        move |machine| {
            operate(machine, implementation, |machine| {
                if machine.check_image(slots.primary(), 0, second).is_ok() {
                    implementation.confirm(&mut machine.devices(), &slots)?;
                    return Ok(true);
                }
                implementation.request(&mut machine.devices(), &slots)?;
                Ok(false)
            })
        },
        move |machine| {
            machine.check_image(slots.primary(), 0, second)?;
            machine.check_image(slots.upgrade(), 0, first)
        },
    )
}

fn install_and_revert<'a>(
    config: &Config,
    implementation: &'a dyn Implementation,
    images: &'a Images,
    name: String,
) -> Scenario<'a> {
    let slots = *config.slots();
    let Images { first, second, .. } = images;
    Scenario::new(
        name,
        config,
        move |machine| {
            machine.load(slots.primary(), 0, first);
            machine.load(slots.upgrade(), 1, second);
            // Losses here are covered by the other scenarios. Once this is
            // done, nothing asks for the image again.
            implementation
                .request(&mut machine.devices(), &slots)
                .expect("the request should succeed");
        },
        move |machine| {
            // The new image runs after the first of these, and does nothing.
            for _ in 0..3 {
                implementation.boot(&mut machine.devices(), &slots)?;
            }
            Ok(())
        },
        move |machine| {
            machine.check_image(slots.primary(), 0, first)?;
            machine.check_image(slots.upgrade(), 1, second)
        },
    )
}

fn second_upgrade<'a>(
    config: &Config,
    implementation: &'a dyn Implementation,
    images: &'a Images,
    name: String,
) -> Scenario<'a> {
    let slots = *config.slots();
    let Images {
        first,
        second,
        third,
    } = images;
    Scenario::new(
        name,
        config,
        move |machine| {
            machine.load(slots.primary(), 0, first);
            machine.load(slots.upgrade(), 1, second);
        },
        move |machine| {
            operate(machine, implementation, |machine| {
                if machine.check_image(slots.primary(), 0, third).is_ok() {
                    implementation.confirm(&mut machine.devices(), &slots)?;
                    return Ok(true);
                }
                if machine.check_image(slots.primary(), 0, second).is_ok() {
                    implementation.confirm(&mut machine.devices(), &slots)?;
                    implementation.clean_up(&mut machine.devices(), &slots)?;
                    let slot = slots.upgrade();
                    download(machine.devices()[slot.device()], slot, third)?;
                }
                implementation.request(&mut machine.devices(), &slots)?;
                Ok(false)
            })
        },
        move |machine| {
            machine.check_image(slots.primary(), 0, third)?;
            machine.check_image(slots.upgrade(), 0, second)
        },
    )
}

type Upgrade = for<'a> fn(&Config, &'a dyn Implementation, &'a Images, String) -> Scenario<'a>;

/// Run an upgrade on every configuration: without a loss, and then with a
/// sample of losses.
fn test(what: &str, upgrade: Upgrade, implementation: &dyn Implementation) {
    for (index, config) in Config::all().iter().enumerate() {
        let seed = index as u64 * 1000;
        let images = Images::new(config, implementation, seed);
        let name = format!("{what} in {}, image seed {seed}", implementation.name());
        let scenario = upgrade(config, implementation, &images, name);
        for search in [Search::single_loss(2), Search::further_losses(3, 2)] {
            if let Err(failure) = search.sample(&scenario, seed..seed + 10) {
                panic!("{failure}");
            }
        }
    }
}

/// A test of an upgrade for each implementation, as they will not be finished
/// at the same time.
macro_rules! upgrade_tests {
    ($($upgrade:ident: $rust:ident, $c:ident;)*) => {
        $(
            #[test]
            #[ignore = "the Rust implementation is a stub"]
            fn $rust() {
                test(stringify!($upgrade), $upgrade, &RustCode);
            }

            #[test]
            #[ignore = "the C implementation is a stub"]
            fn $c() {
                test(stringify!($upgrade), $upgrade, &CCode);
            }
        )*
    };
}

upgrade_tests! {
    install_and_confirm: install_and_confirm_in_rust, install_and_confirm_in_c;
    install_and_revert: install_and_revert_in_rust, install_and_revert_in_c;
    second_upgrade: second_upgrade_in_rust, second_upgrade_in_c;
}
