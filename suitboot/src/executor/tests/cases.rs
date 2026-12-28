// SPDX-License-Identifier: Apache-2.0

//! Each thing that is refused, with commands that no front end here gives.
//!
//! This is used twice, so that both implementations have the same cases: in the
//! unit tests of this crate, and in `sim/tests/sim/executor.rs`, which runs the
//! C. The module that it is in has the types, and a `Setup` that runs commands.

use super::*;

pub(crate) const PAGE: usize = 64;

/// The start of the primary slot, which is not that of its device.
pub(crate) const PRIMARY_SLOT: usize = PAGE;
pub(crate) const UPGRADE_SLOT: usize = 3 * PAGE;

/// The images fill two pages. The digest covers all but the first and the
/// last 8 bytes.
pub(crate) const CONTENT: Content = Content {
    offset: 8,
    size: 112,
    start: 24,
};

pub(crate) fn image(first: u8) -> [u8; 2 * PAGE] {
    core::array::from_fn(|index| first + index as u8 / 5)
}

fn digest(image: &[u8]) -> Digest {
    let mut hasher = DigestHasher::like(&Digest::Sha256([0; 32]));
    hasher.update(image);
    hasher.finish()
}

impl Setup {
    /// Check that these are refused, and change nothing.
    fn refuses(&mut self, commands: &[Command], expected: Error) {
        let result = self.install(commands);
        assert_eq!(result, (Err(expected), false), "{commands:?}");
        assert_eq!(self.flash.changes, 0, "{commands:?}");
    }
}

/// Where an image starts, given the offset in its slot.
fn started(offset: u32) -> Result<Option<(usize, u32)>, Error> {
    Ok(Some((0, PRIMARY_SLOT as u32 + offset)))
}

/// The parameters that the image matches.
fn good(image: &[u8]) -> Parameters {
    Parameters {
        image_digest: Some(digest(&image[8..120])),
        image_size: Some(112),
        source_component: None,
    }
}

fn with_source(source: u32) -> Command {
    Command::OverrideParameters(Parameters {
        source_component: Some(source),
        ..Parameters::default()
    })
}

/// Everything that comes before a swap that is allowed.
fn before_swap() -> [Command; 6] {
    [
        Command::SetComponentIndex(UPGRADE),
        Command::OverrideParameters(good(&image(100))),
        Command::ImageMatch,
        Command::SetComponentIndex(PRIMARY),
        Command::OverrideParameters(good(&image(100))),
        with_source(UPGRADE),
    ]
}

#[test]
fn starts_an_image_that_matches() {
    let commands = [
        Command::SetComponentIndex(PRIMARY),
        Command::OverrideParameters(good(&image(1))),
        Command::ImageMatch,
        Command::Invoke,
    ];
    assert_eq!(Setup::new().primary(CONTENT, &commands), started(24));
}

#[test]
fn a_component_has_to_be_set_and_to_exist() {
    let mut setup = Setup::new();
    for command in [
        Command::OverrideParameters(Parameters::default()),
        Command::ImageMatch,
        Command::Swap,
        Command::Invoke,
        Command::SetComponentIndex(2),
        Command::SetComponentIndex(u32::MAX),
    ] {
        setup.refuses(&[command], Error::CommandRefused);
        let result = setup.primary(CONTENT, &[command]);
        assert_eq!(result, Err(Error::CommandRefused), "{command:?}");
    }
}

#[test]
fn a_match_needs_the_right_parameters() {
    let mut setup = Setup::new();
    let right = good(&image(1));
    let mut check = |content, parameters, expected| {
        let commands = [
            Command::SetComponentIndex(PRIMARY),
            Command::OverrideParameters(parameters),
            Command::ImageMatch,
        ];
        assert_eq!(setup.primary(content, &commands), expected);
    };
    check(CONTENT, right, Ok(None));
    let missing = Parameters {
        image_digest: None,
        ..right
    };
    check(CONTENT, missing, Err(Error::CommandRefused));
    let missing = Parameters {
        image_size: None,
        ..right
    };
    check(CONTENT, missing, Err(Error::CommandRefused));
    check(CONTENT, good(&image(100)), Err(Error::NotAuthenticated));

    // The metadata has a size that is signed, and the front end found
    // another.
    let longer = Parameters {
        image_size: Some(113),
        ..right
    };
    check(CONTENT, longer, Err(Error::NotAuthenticated));
    let content = Content {
        size: 113,
        ..CONTENT
    };
    check(content, right, Err(Error::NotAuthenticated));
    let content = Content {
        offset: 9,
        ..CONTENT
    };
    check(content, right, Err(Error::NotAuthenticated));
}

#[test]
fn a_range_has_to_be_within_the_image() {
    let mut setup = Setup::new();
    for (offset, size, fits) in [
        (0, 128, true),
        (128, 0, true),
        (0, 129, false),
        (1, 128, false),
        (128, 1, false),
        (129, 0, false),
        (1, u32::MAX, false),
        (u32::MAX, 1, false),
        (u32::MAX, u32::MAX, false),
    ] {
        let content = Content {
            offset,
            size,
            start: 0,
        };
        let parameters = Parameters {
            image_size: Some(size),
            ..good(&image(1))
        };
        let commands = [
            Command::SetComponentIndex(PRIMARY),
            Command::OverrideParameters(parameters),
            Command::ImageMatch,
        ];
        let expected = if fits {
            Error::NotAuthenticated
        } else {
            Error::ImageBounds
        };
        assert_eq!(setup.primary(content, &commands), Err(expected));
    }
}

#[test]
fn an_image_is_only_started_after_a_match() {
    let mut setup = Setup::new();
    let set = [
        Command::SetComponentIndex(PRIMARY),
        Command::OverrideParameters(good(&image(1))),
    ];
    let [index, parameters] = set;
    let mut check = |commands: &[Command]| {
        let result = setup.primary(CONTENT, commands);
        assert_eq!(result, Err(Error::CommandRefused), "{commands:?}");
    };
    check(&[index, parameters, Command::Invoke]);
    // The other component does not count, and there is nothing in it.
    let other = Command::SetComponentIndex(UPGRADE);
    check(&[
        index,
        parameters,
        Command::ImageMatch,
        other,
        Command::Invoke,
    ]);
    check(&[other, parameters, Command::ImageMatch]);

    // An image that is not in the primary slot is never started.
    let mut commands = before_swap();
    commands[3] = Command::Invoke;
    setup.refuses(&commands[..4], Error::CommandRefused);
    commands[3] = Command::SetComponentIndex(PRIMARY);
    commands[4] = Command::Invoke;
    setup.refuses(&commands[..5], Error::CommandRefused);
}

#[test]
fn the_start_has_to_be_in_the_content() {
    let mut setup = Setup::new();
    let commands = [
        Command::SetComponentIndex(PRIMARY),
        Command::OverrideParameters(good(&image(1))),
        Command::ImageMatch,
        Command::Invoke,
    ];
    for (start, is_good) in [
        (0, false),
        (7, false),
        (8, true),
        (119, true),
        (120, false),
        (u32::MAX, false),
    ] {
        let result = setup.primary(Content { start, ..CONTENT }, &commands);
        if is_good {
            assert_eq!(result, started(start));
        } else {
            assert_eq!(result, Err(Error::ImageBounds), "{start}");
        }
    }

    // Nothing is authenticated if there is no content.
    let empty = Content {
        offset: 0,
        size: 0,
        start: 0,
    };
    let mut commands = commands;
    commands[1] = Command::OverrideParameters(Parameters {
        image_digest: Some(digest(&[])),
        image_size: Some(0),
        source_component: None,
    });
    let result = setup.primary(empty, &commands);
    assert_eq!(result, Err(Error::ImageBounds));
}

#[test]
fn a_swap_needs_a_match_on_its_source() {
    let mut setup = Setup::new();
    let [index, parameters, matches, primary, content, source] = before_swap();
    let swap = Command::Swap;
    let refused = Error::CommandRefused;
    setup.refuses(
        &[index, parameters, primary, content, source, swap],
        refused,
    );
    setup.refuses(
        &[index, parameters, matches, primary, content, swap],
        refused,
    );
    let itself = with_source(PRIMARY);
    setup.refuses(
        &[index, parameters, matches, primary, itself, swap],
        refused,
    );
    // The primary slot is always the destination.
    setup.refuses(&[index, parameters, matches, source, swap], refused);
    setup.refuses(&[index, parameters, matches, itself, swap], refused);
    // That is so even if the primary slot has the right source.
    setup.refuses(
        &[primary, content, source, index, parameters, matches, swap],
        refused,
    );
    // It has no whole image to match before the swap.
    setup.refuses(&[primary, content, matches], refused);

    let wrong = Command::OverrideParameters(good(&image(1)));
    setup.refuses(&[index, wrong, matches], Error::NotAuthenticated);

    // There is nothing to swap with when an image is only started.
    let old = Command::OverrideParameters(good(&image(1)));
    let commands = [primary, old, matches, source, swap];
    assert_eq!(setup.primary(CONTENT, &commands), Err(refused));
    assert_eq!(setup.flash.changes, 0);
}

#[test]
fn a_swap_needs_every_page_to_match_the_table() {
    let mut commands = [Command::Swap; 7];
    commands[..6].copy_from_slice(&before_swap());
    // The digest does not cover these. They are in the last page of the old
    // image, where it was copied to first.
    for at in [UPGRADE_SLOT + 2 * PAGE, UPGRADE_SLOT + 3 * PAGE - 1] {
        let mut setup = Setup::new();
        setup.flash.data[at] ^= 1;
        setup.refuses(&commands, Error::PageMismatch);
    }

    // Nor these, but the swap replaces both pages. So it looks as if it got that
    // far, and the last page of the new image should be in the primary slot.
    for at in [UPGRADE_SLOT + 2 * PAGE - 1, PRIMARY_SLOT] {
        let mut setup = Setup::new();
        setup.flash.data[at] ^= 1;
        setup.refuses(&commands, Error::NotAuthenticated);
    }
    // If it is there, the first page of the old image should be out of the way.
    let mut setup = Setup::new();
    setup.flash.data[PRIMARY_SLOT] ^= 1;
    setup.flash.data[PRIMARY_SLOT + PAGE..][..PAGE].copy_from_slice(&image(100)[PAGE..]);
    setup.refuses(&commands, Error::PageMismatch);

    // Nothing depends on the page that is replaced first.
    let mut setup = Setup::new();
    setup.flash.data[PRIMARY_SLOT + 2 * PAGE - 1] ^= 1;
    assert_eq!(setup.install(&commands), (Ok(None), true));
    assert_eq!(setup.flash.data[PRIMARY_SLOT..][..2 * PAGE], image(100));
    assert_eq!(
        setup.flash.data[UPGRADE_SLOT + PAGE..][..2 * PAGE],
        image(1)
    );
}

/// What was found out before a swap does not count after it.
#[test]
fn a_swap_forgets_what_matched() {
    let mut commands = [Command::Swap; 10];
    commands[..6].copy_from_slice(&before_swap());
    let set = Command::SetComponentIndex;
    for (after, expected) in [
        (&[Command::Invoke][..], Err(Error::CommandRefused)),
        (&[Command::Swap], Err(Error::CommandRefused)),
        (
            &[set(UPGRADE), Command::ImageMatch],
            Err(Error::CommandRefused),
        ),
        (&[Command::ImageMatch], Ok(None)),
        (&[Command::ImageMatch, Command::Invoke], started(24)),
    ] {
        let mut setup = Setup::new();
        let end = 7 + after.len();
        commands[7..end].copy_from_slice(after);
        let result = setup.install(&commands[..end]);
        assert_eq!(result, (expected, true), "{after:?}");
        assert_eq!(
            setup.flash.data[PRIMARY_SLOT..][..2 * PAGE],
            image(100),
            "{after:?}"
        );
    }
}

/// The parameters that are set for all of them are there for each one later, as
/// in sample 21.
#[test]
fn parameters_can_be_set_for_all_components() {
    let set = Command::SetComponentIndex;
    let commands = [
        Command::SetAllComponents,
        Command::OverrideParameters(good(&image(100))),
        set(UPGRADE),
        Command::ImageMatch,
        set(PRIMARY),
        with_source(UPGRADE),
        Command::Swap,
        Command::ImageMatch,
        Command::Invoke,
    ];
    let mut setup = Setup::new();
    assert_eq!(setup.install(&commands), (started(24), true));

    // The source as well. It means nothing for the upgrade slot.
    let commands = [
        Command::SetAllComponents,
        Command::OverrideParameters(Parameters {
            source_component: Some(UPGRADE),
            ..good(&image(100))
        }),
        set(UPGRADE),
        Command::ImageMatch,
        set(PRIMARY),
        Command::Swap,
        Command::ImageMatch,
        Command::Invoke,
    ];
    let mut setup = Setup::new();
    assert_eq!(setup.install(&commands), (started(24), true));
}

/// A value that is set for all of them replaces the one that each had, and leaves
/// the others alone. One that is then set for one changes only that.
#[test]
fn a_component_can_differ_from_the_rest() {
    let set = Command::SetComponentIndex;
    let all = Command::SetAllComponents;
    let new = Command::OverrideParameters(good(&image(100)));
    let old = Command::OverrideParameters(good(&image(1)));
    let source = with_source(UPGRADE);
    let (matches, swap) = (Command::ImageMatch, Command::Swap);
    let refused = Err(Error::NotAuthenticated);

    // Only the primary slot has the wrong digest, which is found after the swap.
    let commands = [
        all,
        new,
        set(PRIMARY),
        old,
        source,
        set(UPGRADE),
        matches,
        set(PRIMARY),
        swap,
        matches,
    ];
    assert_eq!(Setup::new().install(&commands), (refused, true));
    // Only the upgrade slot has it.
    let mut setup = Setup::new();
    setup.refuses(
        &[all, new, set(UPGRADE), old, matches],
        Error::NotAuthenticated,
    );
    let commands = [all, old, set(UPGRADE), new, set(PRIMARY), matches];
    assert_eq!(setup.primary(CONTENT, &commands), Ok(None));

    // Each has a size of its own, and then they all get the digest.
    let size = Command::OverrideParameters(Parameters {
        image_digest: None,
        ..good(&image(100))
    });
    let digest = Command::OverrideParameters(Parameters {
        image_size: None,
        ..good(&image(100))
    });
    let commands = [
        set(PRIMARY),
        size,
        source,
        set(UPGRADE),
        old,
        all,
        digest,
        set(UPGRADE),
        matches,
        set(PRIMARY),
        swap,
        matches,
    ];
    assert_eq!(Setup::new().install(&commands), (Ok(None), true));
}

/// Nothing else can be done with all of them, even if it could be with each. What
/// matched before does again once that component is the current one.
#[test]
fn only_parameters_are_for_all_components() {
    let mut setup = Setup::new();
    let all = Command::SetAllComponents;
    let refused = Error::CommandRefused;
    for command in [Command::ImageMatch, Command::Swap, Command::Invoke] {
        setup.refuses(&[all, command], refused);
        let mut commands = [all; 8];
        commands[..6].copy_from_slice(&before_swap());
        commands[7] = command;
        setup.refuses(&commands, refused);

        let commands = [
            Command::SetComponentIndex(PRIMARY),
            Command::OverrideParameters(good(&image(1))),
            Command::ImageMatch,
            all,
            command,
        ];
        assert_eq!(setup.primary(CONTENT, &commands), Err(refused));
        assert_eq!(setup.flash.changes, 0);
        let commands = [&commands[..4], &commands[..1], &[Command::Invoke]].concat();
        assert_eq!(setup.primary(CONTENT, &commands), started(24));
    }
}

#[test]
fn only_the_current_component_counts_as_matched() {
    let set = Command::SetComponentIndex;
    let commands = [
        set(PRIMARY),
        Command::OverrideParameters(good(&image(1))),
        Command::ImageMatch,
        Command::SetAllComponents,
        set(UPGRADE),
        set(PRIMARY),
    ];
    let expected = [false, false, false, true, false, false, true];
    for (count, expected) in expected.into_iter().enumerate() {
        let matches = Setup::new().matches(&commands[..count]);
        assert_eq!(matches, expected, "after {count}");
    }
}

/// The sequences that stand for the metadata of an image without any do
/// what they are for.
#[test]
fn synthesized_sequences_are_accepted() {
    let mut setup = Setup::new();
    let mut run = |sequence: &[Sequence], image: &[u8]| {
        let digest = digest(&image[8..120]);
        let commands: Vec<_> = (sequence.iter())
            .flat_map(|&sequence| synthesize(sequence, digest, 112))
            .collect();
        if sequence[0] == Sequence::Install {
            let (result, has_swapped) = setup.install(&commands);
            assert!(has_swapped);
            result
        } else {
            setup.primary(CONTENT, &commands)
        }
    };
    assert_eq!(run(&[Sequence::Install], &image(100)), Ok(None));
    assert_eq!(run(&[Sequence::Validate], &image(100)), Ok(None));
    let both = [Sequence::Validate, Sequence::Invoke];
    assert!(run(&both, &image(100)).unwrap().is_some());
    assert_eq!(run(&both, &image(1)), Err(Error::NotAuthenticated));
    assert_eq!(
        run(&[Sequence::Invoke], &image(100)),
        Err(Error::CommandRefused)
    );
}
