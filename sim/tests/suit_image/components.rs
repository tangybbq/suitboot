// SPDX-License-Identifier: Apache-2.0

//! Whole upgrades with other manifests than the usual one, and a power loss at every
//! point.
//!
//! An image with one component can only be the old one, as it takes two to install an
//! image. It cannot be put back either.

use sim::{Config, Image, Search};

use crate::configs;
use crate::format::{STARTS, keys};
use crate::image::{
    Manifest, body, image_match, set_content, set_index, set_source, sha256, signed_at, swap,
};
use crate::lifetime::End;
use crate::system::Code;
use crate::upgrades::{Setup, Steps};

on_both_and_each_config! {
    an_old_image_with_one_component_can_be_upgraded,
    an_old_image_without_an_install_sequence_can_be_upgraded,
    an_install_sequence_can_go_on_after_the_swap,
}

/// Replace an image of a setup by one with the same body size and another manifest. `key`
/// is the position of its key.
fn image(config: &Config, seed: u8, key: usize, manifest: impl Fn(&[u8]) -> Manifest) -> Image {
    let body = body(seed, 60);
    let data = signed_at(STARTS[key], &body, &manifest(&body), &keys()[key]);
    Image::from_data(config, data, STARTS[key])
}

fn survives_a_loss(setup: &Setup, steps: Steps<'_>) {
    let stats = setup.search(steps, |scenario| {
        let result = Search::single_loss(0).exhaustive(scenario, 0..1);
        result.unwrap_or_else(|failure| panic!("{failure}"))
    });
    println!("{stats:?}");
    assert!(stats.runs > 50);
}

/// A setup where this is the manifest of the old image.
fn upgrade_from(code: Code, index: usize, old: impl Fn(&[u8]) -> Manifest) -> Setup {
    let config = &configs()[index];
    let mut setup = Setup::with_bodies(code, config, 1, 70);
    setup.old = image(config, 1, 0, old);
    setup
}

/// The new image stays, whether or not it is confirmed. It can be put back itself.
fn an_old_image_with_one_component_can_be_upgraded(code: Code, index: usize) {
    let setup = upgrade_from(code, index, Manifest::boot_only);
    survives_a_loss(&setup, &[(1, End::Stays), (2, End::Reverted)]);
    survives_a_loss(&setup, &[(1, End::Kept)]);
}

/// The new image stays here too, though the old one has both components.
fn an_old_image_without_an_install_sequence_can_be_upgraded(code: Code, index: usize) {
    let setup = upgrade_from(code, index, |body| Manifest {
        install: None,
        ..Manifest::swap(body)
    });
    survives_a_loss(&setup, &[(1, End::Stays), (2, End::Kept)]);
}

/// Several commands are read from where the swap put the image. The other image is
/// shorter, and has something else there.
fn an_install_sequence_can_go_on_after_the_swap(code: Code, index: usize) {
    let longer = |body: &[u8]| {
        let content = || set_content(sha256(body), body.len() as u32);
        let install = [
            [set_index(1), content(), image_match()].concat(),
            [set_index(0), set_source(1), swap()].concat(),
            [set_index(1), set_index(0), content(), image_match()].concat(),
            [set_index(0), content(), image_match()].concat(),
        ];
        Manifest {
            install: Some(install.concat()),
            ..Manifest::swap(body)
        }
    };
    let config = &configs()[index];
    let mut setup = Setup::with_bodies(code, config, 45, 70);
    setup.new = image(config, 2, 1, longer);
    survives_a_loss(&setup, &[(1, End::Reverted)]);
    // It is then also the one that a revert puts back.
    setup.old = image(config, 1, 0, longer);
    setup.new = Setup::with_bodies(code, config, 45, 70).new;
    survives_a_loss(&setup, &[(1, End::Reverted)]);
}
