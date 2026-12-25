// SPDX-License-Identifier: Apache-2.0

//! What a search covers and reports, using code that is trivial.

use std::cell::RefCell;
use std::collections::HashSet;

use sim::{Config, Scenario, Search, Step};
use suitboot::flash::{Error, Flash};

/// A scenario on one device with pages of 32 bytes and writes of 8, which
/// has no check of its own.
fn scenario<'a>(code: impl Fn(&mut dyn Flash) -> Result<(), Error> + 'a) -> Scenario<'a> {
    Scenario::new(
        "a test",
        &Config::tiny_sectored(),
        |_| (),
        move |machine| code(machine.devices().remove(0)),
        |_| Ok(()),
    )
}

/// Replace a page, whatever it has in it.
fn replace(flash: &mut dyn Flash) -> Result<(), Error> {
    flash.erase(0, 32)?;
    flash.write(0, &[1; 32])
}

#[test]
fn tries_every_point() {
    let run = |search: Search, seeds| search.exhaustive(&scenario(replace), 0..seeds).unwrap();
    // No loss, and the three points of each operation that damage something.
    assert_eq!(run(Search::single_loss(0), 1).runs, 7);
    assert_eq!(run(Search::single_loss(0), 5).runs, 35);
    // The same again after each of those.
    assert_eq!(run(Search::further_losses(2, 0), 1).runs, 1 + 6 + 36);
    // A clean reset, at two points, either before or after a loss. After a
    // loss it can also be before the first operation.
    assert_eq!(
        run(Search::single_loss(1), 1).runs,
        1 + 6 + 2 + 2 * 6 + 6 * (2 + 1)
    );
}

#[test]
fn resets_change_what_is_unstable() {
    let contents_seen = |resets| {
        let seen = RefCell::new(HashSet::new());
        let scenario = scenario(|flash| {
            let mut page = [0; 32];
            flash.read_unstable(0, &mut page)?;
            seen.borrow_mut().insert(page);
            replace(flash)
        });
        Search::single_loss(resets)
            .exhaustive(&scenario, 0..1)
            .unwrap();
        drop(scenario);
        seen.into_inner().len()
    };
    // The first boot after a loss sees old, new, or partly written flash.
    // Only later ones see it change.
    let (first, second, third) = (contents_seen(0), contents_seen(1), contents_seen(2));
    assert!(first < second && second < third, "{first} {second} {third}");
}

#[test]
fn samples_are_repeatable() {
    let scenario = scenario(replace);
    let search = Search::further_losses(3, 3);
    let stats = search.sample(&scenario, 0..50).unwrap();
    // Each one ends only when a limit is passed.
    assert!(stats.runs > 50 * 3, "{stats:?}");
    assert_eq!(search.sample(&scenario, 0..50).unwrap(), stats);
}

/// Check that a single loss makes the code fail in the way expected.
fn assert_fails(code: impl Fn(&mut dyn Flash) -> Result<(), Error>, expected: &str) {
    let failure = Search::single_loss(0)
        .exhaustive(&scenario(code), 0..1)
        .unwrap_err();
    assert!(failure.reason().contains(expected), "{failure}");
}

#[test]
fn finds_mistakes() {
    assert_fails(|flash| flash.erase(1, 32), "flash violation");
    assert_fails(|_| panic!("on purpose"), "panic: on purpose");
    assert_fails(|_| Err(Error::Ecc), "failed with Ecc");
    // The loss is not passed up.
    assert_fails(
        |flash| {
            let _ = replace(flash);
            Ok(())
        },
        "after power was lost",
    );
    assert_fails(
        |flash| flash.erase(0, 32).map_err(|_| Error::Device),
        "returned Err(Device) after power was lost",
    );
    // It takes data that reads correctly to be good.
    assert_fails(
        |flash| {
            let mut page = [0; 32];
            flash.read_unstable(0, &mut page)?;
            if page == [1; 32] {
                return Ok(());
            }
            replace(flash)
        },
        "still unstable",
    );
}

#[test]
fn reports_a_first_loss_that_was_moved() {
    // The second write uses the last rewrite, so the simulated flash does not
    // interrupt it. Real flash could be interrupted there.
    let code = |flash: &mut dyn Flash| {
        replace(flash)?;
        flash.write(0, &[1; 32])
    };
    assert_fails(code, "this loss was moved");
    let failure = Search::further_losses(2, 0)
        .exhaustive(&scenario(code), 0..1)
        .unwrap_err();
    assert!(failure.reason().contains("this loss was moved"));
    assert_eq!(failure.steps(), [Step::Cut(8)]);
}

#[test]
fn counts_further_losses_that_were_moved() {
    // Without an erase, repeating the write after a loss uses the last
    // rewrite.
    let scenario = scenario(|flash| flash.write(0, &[1; 32]));
    let search = Search::single_loss(0);
    assert_eq!(search.exhaustive(&scenario, 0..1).unwrap().adjusted, 0);
    let search = Search::further_losses(2, 0);
    let stats = search.exhaustive(&scenario, 0..1).unwrap();
    assert_eq!((stats.runs, stats.adjusted), (1 + 3, 3 * 3));
}

#[test]
fn a_failure_has_what_is_needed_to_repeat_it() {
    let scenario = scenario(|flash| {
        // This is wrong if the write was interrupted, but nearly done.
        let mut page = [0; 32];
        flash.read_unstable(0, &mut page)?;
        if page == [1; 32] {
            return Ok(());
        }
        replace(flash)
    });
    let search = Search::further_losses(2, 0);
    let failure = search.exhaustive(&scenario, 7..8).unwrap_err();
    let text = failure.to_string();
    let steps = format!("steps: {:?}", failure.steps());
    for part in [
        "scenario: a test",
        "configuration: tiny sectored; device 0: size",
        "unstable: Held, losses: 2, resets: 0",
        "seed: 7",
        &steps,
    ] {
        assert!(text.contains(part), "{part:?} is not in {text}");
    }
    let again = search
        .replay(&scenario, failure.seed(), failure.steps())
        .unwrap_err();
    assert_eq!(again.to_string(), text);
}
