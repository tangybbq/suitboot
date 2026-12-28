// SPDX-License-Identifier: Apache-2.0

//! Manifests that are properly signed, whatever they say.

use sim::Machine;
use simflash::Unstable;

use crate::check::{assert_accepted, assert_refused, installs, starts, system, system_on};
use crate::image::{
    HEADER, Item, Key, Manifest, body, image_match, invoke, set_content, set_index, set_source,
    sha256, signed, swap, swap_image,
};
use crate::system::Code;
use crate::{configs, sectored};

on_both! {
    an_old_image_that_cannot_be_installed_does_not_stop_an_upgrade,
    an_old_image_that_can_be_installed_comes_back,
    a_mistake_after_the_swap_is_found_too_late,
}

const BODY: usize = 45;

/// An image with the swap manifest, after a change to that.
fn changed(change: impl FnOnce(&mut Manifest)) -> Vec<u8> {
    let body = body(1, BODY);
    let mut manifest = Manifest::swap(&body);
    change(&mut manifest);
    signed(&body, &manifest, &Key::new(1))
}

/// That is a mistake by whoever signed the old one. The new one stays, though it was
/// not confirmed.
fn an_old_image_that_cannot_be_installed_does_not_stop_an_upgrade(code: Code) {
    let key = Key::new(1);
    let (old, new) = (body(1, BODY), body(2, BODY + 5));
    let mut no_install = Manifest::swap(&old);
    no_install.install = None;
    let new = swap_image(&new, &key);
    for config in configs() {
        let system = system_on(code, config);
        for manifest in [&no_install, &Manifest::boot_only(&old)] {
            let old = signed(&old, manifest, &key);
            assert!(starts(&system, &old));
            assert!(!installs(&system, &old));
            let mut machine = Machine::new(&system.config, 1, Unstable::Varying);
            system.load(&mut machine, &old);
            system.upgrade(&mut machine, &new).unwrap();
            for _ in 0..3 {
                assert_eq!(system.boot(&mut machine), Ok(HEADER));
                assert!(system.has(&machine, &new));
            }
            system.clean_up(&mut machine).unwrap();
        }
    }
}

/// With an install sequence, it comes back.
fn an_old_image_that_can_be_installed_comes_back(code: Code) {
    let key = Key::new(1);
    let old = swap_image(&body(1, BODY), &key);
    // The manifest is in other places in this one.
    let new = swap_image(&body(2, BODY + 70), &key);
    for config in configs() {
        let system = system_on(code, config);
        for (old, new) in [(&old, &new), (&new, &old)] {
            let mut machine = Machine::new(&system.config, 1, Unstable::Varying);
            system.load(&mut machine, old);
            system.upgrade(&mut machine, new).unwrap();
            for expected in [new, old, old] {
                assert_eq!(system.boot(&mut machine), Ok(HEADER));
                assert!(system.has(&machine, expected), "{}", system.config);
            }
            system.clean_up(&mut machine).unwrap();
        }
    }
}

/// What is in it would be refused in another sequence, or do something.
#[test]
fn a_payload_fetch_is_never_run() {
    let system = system(sectored());
    for commands in [
        vec![Item::Uint(21), Item::Uint(2)],
        vec![Item::Uint(99)],
        invoke(),
        [set_index(0), set_source(1), swap()].concat(),
    ] {
        let image = changed(|manifest| manifest.payload_fetch = Some(commands.clone()));
        assert_accepted(&system, &image, "with a payload-fetch");
        let image = changed(|manifest| manifest.install = Some(commands.clone()));
        assert!(!installs(&system, &image), "{commands:?}");
    }
}

/// There is no protection against rollback yet.
#[test]
fn the_sequence_number_is_not_used() {
    let system = system(sectored());
    for number in [0, 6, 8, u64::MAX] {
        assert_accepted(&system, &changed(|it| it.number = number), "a number");
    }
}

/// The executor checks what the manifest leaves out.
#[test]
fn a_manifest_that_leaves_out_a_check_is_refused() {
    let system = system(sectored());
    let index = set_index;
    let content = set_content(sha256(&body(1, BODY)), BODY as u32);

    let no_match = changed(|it| it.validate = Some(index(0)));
    assert!(!starts(&system, &no_match));
    let no_validate = changed(|it| it.validate = None);
    assert!(!starts(&system, &no_validate));
    let no_invoke = changed(|it| it.invoke = None);
    assert!(!starts(&system, &no_invoke));
    let not_primary = changed(|it| it.invoke = Some([index(1), invoke()].concat()));
    assert!(!starts(&system, &not_primary));
    // A match in the same sequence is as good.
    let later = changed(|it| {
        it.validate = None;
        it.invoke = Some([index(0), image_match(), invoke()].concat());
    });
    assert!(starts(&system, &later));

    for (name, install) in [
        ("no match", vec![index(0), set_source(1), swap()]),
        (
            "a match of the primary slot",
            vec![index(0), image_match(), set_source(1), swap()],
        ),
        ("no swap", vec![index(1), image_match()]),
        (
            "no source",
            vec![index(1), image_match(), index(0), content.clone(), swap()],
        ),
    ] {
        let image = changed(|it| it.install = Some(install.concat()));
        assert!(!installs(&system, &image), "{name}");
        // That is only about how to install it.
        assert!(starts(&system, &image), "{name}");
    }
}

/// This is only found once the pages were swapped. The image is signed, and is
/// started. But the upgrade never ends, as `docs/commands.md` says.
fn a_mistake_after_the_swap_is_found_too_late(code: Code) {
    let system = system_on(code, sectored());
    let old = swap_image(&body(9, 30), &Key::new(1));
    for extra in [invoke(), vec![Item::Uint(99), Item::Uint(0)]] {
        let new = changed(|it| it.install.as_mut().unwrap().extend(extra.clone()));
        let mut machine = Machine::new(&system.config, 1, Unstable::Varying);
        system.load(&mut machine, &old);
        system.upgrade(&mut machine, &new).unwrap();
        for _ in 0..3 {
            assert_eq!(system.boot(&mut machine), Ok(HEADER));
            assert!(system.has(&machine, &new));
        }
    }
}

/// The header says how large the body is, which is not signed. The manifest has to
/// agree.
#[test]
fn the_sizes_of_the_body_have_to_agree() {
    let key = Key::new(1);
    let whole = body(1, BODY);
    for config in configs() {
        let system = system(config);
        for size in [0, 1, BODY - 1, BODY + 1, 1000, u32::MAX as usize] {
            // The digest is that of the body, as the header has it.
            let mut manifest = Manifest::swap(&whole);
            manifest.shared[2..].clone_from_slice(&set_content(sha256(&whole), size as u32));
            let image = signed(&whole, &manifest, &key);
            assert_refused(&system, &image, &format!("{size} for {BODY}"));
            // It is that of the size in the manifest.
            if size < BODY {
                let image = signed(&whole, &Manifest::swap(&whole[..size]), &key);
                assert_refused(&system, &image, &format!("the first {size}"));
            }
        }
        assert_accepted(&system, &swap_image(&whole, &key), "all of it");
    }
}

#[test]
fn an_image_without_a_body_is_refused() {
    let system = system(sectored());
    assert_refused(&system, &swap_image(&[], &Key::new(1)), "no body");
    assert_accepted(&system, &swap_image(&[7], &Key::new(1)), "one byte");
}
