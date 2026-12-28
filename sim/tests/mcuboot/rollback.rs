// SPDX-License-Identifier: Apache-2.0

//! Rollback protection with signed images, whose counters are read from flash. The tests
//! for SUIT have this file too, and `format` has what differs.
//!
//! `rollback_comparison` and `rollback_counter` have the exhaustive tests, where the
//! images have no metadata.

use std::cell::Cell;

use sim::{Calls, Config, Image, Machine, RustCode, Scenario, Search, Start};
use simflash::Unstable;
use suitboot::flash::Error;
use suitboot::layout::Slot;

use crate::format;
use crate::liar::{Liar, Lie};
use crate::lifetime::End;
use crate::setup::Setup;
use crate::system::Code;
use crate::watched;

upgrade_on_both! {
    upgrades_survive_a_loss_on_sectored_flash,
    upgrades_survive_a_loss_on_paged_flash,
    refused_upgrades_survive_a_loss_on_sectored_flash,
    refused_upgrades_survive_a_loss_on_paged_flash,
}

/// Sectored and paged flash.
fn configs() -> impl Iterator<Item = Config> {
    crate::configs().into_iter().take(2)
}

/// The first new image is reverted. The next one is lower than that, but higher than the
/// one that is running, and is confirmed.
fn upgrades_survive_a_loss(code: Code, index: usize) {
    let config = configs().nth(index).unwrap();
    let setup = Setup::with_counters(code, &config, [5, 7, 6]);
    let steps = &[(1, End::Reverted), (2, End::Kept)];
    let stats = setup.search(steps, |scenario| {
        let result = Search::single_loss(0).exhaustive(scenario, 0..1);
        result.unwrap_or_else(|failure| panic!("{failure}"))
    });
    println!("{stats:?}");
    assert!(stats.runs > 50);
}

fn upgrades_survive_a_loss_on_sectored_flash(code: Code) {
    upgrades_survive_a_loss(code, 0);
}

fn upgrades_survive_a_loss_on_paged_flash(code: Code) {
    upgrades_survive_a_loss(code, 1);
}

/// The first new image is refused, and is never started. The next one is installed in the
/// end, whatever is interrupted.
fn refused_upgrades_survive_a_loss(code: Code, index: usize) {
    let config = configs().nth(index).unwrap();
    // Only the comparison refuses an equal one.
    let refused: &[u8] = if cfg!(feature = "rollback-comparison") {
        &[4, 5]
    } else {
        &[4]
    };
    for &refused in refused {
        let stats = watched::search(code, |code| {
            let setup = Setup::with_counters(code, &config, [5, refused, 6]);
            let (system, next) = (&setup.system, &setup.next);
            let is_confirmed = Cell::new(false);
            // Boot, and give whether the next image runs.
            let boot = |machine: &mut Machine| {
                let start = system.boot(machine);
                let value = machine.counter().sim().inspect();
                assert!(value <= if is_confirmed.get() { 6 } else { 5 }, "{value}");
                start?;
                let is_next = system.has(machine, next.data());
                assert!(is_next || system.has(machine, setup.old.data()));
                // The refused one starts somewhere else.
                assert_eq!(start, Ok(next.start()));
                Ok::<_, Error>(is_next)
            };
            let scenario = Scenario::new(
                format!("{refused} is refused, and 6 is not"),
                &config,
                |machine| {
                    is_confirmed.set(false);
                    machine.counter().sim().load(5);
                    setup.requested(machine);
                },
                |machine| {
                    if !boot(machine)? {
                        // The refusal is over, or this would fail.
                        system.upgrade(machine, next.data())?;
                        assert!(boot(machine)?);
                    }
                    is_confirmed.set(true);
                    system.confirm(machine)?;
                    assert!(boot(machine)?);
                    Ok(())
                },
                |machine| {
                    if cfg!(feature = "rollback-counter") {
                        assert_eq!(machine.counter().sim().inspect(), 6);
                    }
                    machine.check_image(config.slots().primary(), 0, next)
                },
            )
            .with_unstable_trailer(system.trailer);
            let result = Search::single_loss(0).exhaustive(&scenario, 0..1);
            result.unwrap_or_else(|failure| panic!("{failure}"))
        });
        assert!(stats.runs > 50);
    }
}

fn refused_upgrades_survive_a_loss_on_sectored_flash(code: Code) {
    refused_upgrades_survive_a_loss(code, 0);
}

fn refused_upgrades_survive_a_loss_on_paged_flash(code: Code) {
    refused_upgrades_survive_a_loss(code, 1);
}

// Flash that changes. In both formats, the counter is read from flash once more after it was
// hashed: SUIT does that when it opens the manifest, and the MCUboot format once the image
// matches. The flash only changes until something is written, as a wrong copy is not about
// the counter.

/// Where an image has its counter. That is all that changes in these tests.
struct Place {
    slot: Slot,
}

impl Place {
    /// `image` is at the start of `slot`, and has this counter.
    fn new(slot: Slot, image: &Image, counter: u8) -> Self {
        let bytes = format::counter_bytes(counter);
        let is_here = |window: &[u8]| window == bytes;
        let mut found = image.data().windows(bytes.len());
        let at = found.position(is_here).unwrap() as u32;
        assert!(!found.any(is_here), "the place is not clear");
        Place {
            slot: Slot::new(slot.device(), slot.offset() + at, bytes.len() as u32),
        }
    }
}

/// What is known after a boot with flash that changes.
struct Outcome {
    machine: Machine,
    /// Where in the primary slot the image starts.
    start: Result<u32, Error>,
    /// How often the place was read.
    reads: usize,
}

/// Boot a system on flash that lies, and give the calls as well.
fn boot_once(setup: &Setup, machine: &mut Machine, liar: &Liar) -> (Result<Start, Error>, Calls) {
    let system = &setup.system;
    let (code, slots) = (system.code, system.config.slots());
    let mut found = None;
    let run = machine.run(None, |machine| {
        let mut buffer = system.buffer();
        #[cfg(feature = "rollback-counter")]
        let mut counter = machine.counter().clone();
        found = Some(liar.on(machine.devices(), |devices| {
            let devices = devices.iter_mut().map(|flash| &mut **flash as _).collect();
            #[cfg(feature = "rollback-counter")]
            return sim::record_with_counter(devices, &mut counter, None, |devices, counter| {
                code.boot_with_counter(devices, slots, &system.anchors, counter, &mut buffer)
            });
            #[cfg(not(feature = "rollback-counter"))]
            sim::record(devices, None, |devices| {
                code.boot(devices, slots, &system.anchors, &mut buffer)
            })
        }));
        Ok(())
    });
    assert_eq!(run, Ok(Ok(())), "{:?}", liar.lie());
    found.unwrap()
}

/// Boot a system in both languages, and check that they do the same. What starts is always
/// one of the signed images.
fn boot_lying(
    config: &Config,
    counters: [u8; 3],
    prepare: &impl Fn(&Setup, &mut Machine),
    place: &Place,
    other: &[u8],
    lie: Lie,
) -> Outcome {
    let boot = |code: Code| {
        let setup = Setup::with_counters(code, config, counters);
        let mut machine = Machine::new(config, 1, Unstable::Varying);
        prepare(&setup, &mut machine);
        let liar = Liar::new(place.slot, lie, other);
        let (start, calls) = boot_once(&setup, &mut machine, &liar);
        let value = machine.counter().sim().inspect();
        let start = start.map(|start| setup.system.offset(&start));
        if let Ok(start) = start {
            let is_there =
                |image: &&Image| start == image.start() && setup.system.has(&machine, image.data());
            assert!([&setup.old, &setup.new].iter().any(is_there), "{lie:?}");
        }
        let reads = liar.reads();
        let outcome = Outcome {
            machine,
            start,
            reads,
        };
        (outcome, calls, value)
    };
    let in_rust = boot(&RustCode);
    if cfg!(c_upgrades) {
        let in_c = boot(&sim::CCode);
        assert_eq!(in_rust.0.start, in_c.0.start, "{lie:?} {other:?}: {config}");
        assert_eq!(in_rust.2, in_c.2, "{lie:?} {other:?}: {config}");
        assert!(in_rust.1 == in_c.1, "{lie:?} {other:?}: the calls differ");
    }
    in_rust.0
}

/// Give other data in one read of the place, and from one read on, for each of the reads.
/// `check` is given that, and whether it is only one.
fn change_each_read(
    config: &Config,
    counters: [u8; 3],
    prepare: impl Fn(&Setup, &mut Machine),
    place: &Place,
    other: &[u8],
    mut check: impl FnMut(usize, bool, Outcome),
) {
    for number in 0.. {
        let mut is_over = true;
        for is_once in [false, true] {
            let lie = if is_once {
                Lie::OnlyBeforeWrites(number)
            } else {
                Lie::FromBeforeWrites(number)
            };
            let outcome = boot_lying(config, counters, &prepare, place, other, lie);
            if outcome.reads > number {
                is_over = false;
                check(number, is_once, outcome);
            }
        }
        if is_over {
            assert!(number > 1, "the counter was hardly read");
            break;
        }
    }
}

/// How often the place is read in an ordinary boot, if it does not change.
#[cfg(feature = "rollback-comparison")]
fn count_reads(config: &Config, counters: [u8; 3], place: &Place) -> usize {
    let prepare = |setup: &Setup, machine: &mut Machine| {
        setup.system.load(machine, setup.old.data());
        machine.counter().sim().load(counters[0].into());
    };
    let other = format::counter_bytes(counters[0]);
    let outcome = boot_lying(
        config,
        counters,
        &prepare,
        place,
        &other,
        Lie::FromBeforeWrites(0),
    );
    assert!(outcome.start.is_ok());
    outcome.reads
}

#[cfg(feature = "rollback-comparison")]
mod comparison {
    use super::*;

    /// Whether the old and the new image are in the primary slot.
    fn has(setup: &Setup, machine: &Machine) -> [bool; 2] {
        [&setup.old, &setup.new].map(|image| setup.system.has(machine, image.data()))
    }

    /// The counter of the old image is wrong once that was authenticated. It could still be
    /// started, so it must not be replaced, which nothing could revert.
    #[test]
    fn a_malformed_counter_of_the_old_image_does_not_lose_it() {
        let counters = [5, 7, 0];
        for config in configs() {
            let setup = Setup::with_counters(&RustCode, &config, counters);
            let place = Place::new(config.slots().primary(), &setup.old, 5);
            // This level does not read the counter in an ordinary boot.
            let to_authenticate = count_reads(&config, counters, &place);
            let mut refused = 0;
            for other in format::malformed_counters(5) {
                let prepare = |setup: &Setup, machine: &mut Machine| setup.requested(machine);
                change_each_read(
                    &config,
                    counters,
                    prepare,
                    &place,
                    &other,
                    |number, is_once, mut outcome| {
                        let machine = &mut outcome.machine;
                        let [has_old, has_new] = has(&setup, machine);
                        assert!(has_old || has_new);
                        if !is_once && number < to_authenticate {
                            // The old image never matched, so it can be replaced.
                            return;
                        }
                        refused += u32::from(has_old);
                        // It is still there, or comes back. The request may not be over.
                        let runs_old = |machine: &mut Machine| {
                            setup.system.boot(machine) == Ok(setup.old.start())
                        };
                        assert!(
                            runs_old(machine) || runs_old(machine),
                            "read {number}: {config}"
                        );
                    },
                );
            }
            assert!(refused > 0, "{config}");
        }
    }

    /// The same with a new image that is older. It would be refused, and a malformed counter
    /// does not change that. Only an old image that never matches is replaced.
    #[test]
    fn a_malformed_counter_does_not_allow_an_older_image() {
        let counters = [5, 4, 0];
        for config in configs() {
            let setup = Setup::with_counters(&RustCode, &config, counters);
            let place = Place::new(config.slots().primary(), &setup.old, 5);
            let to_authenticate = count_reads(&config, counters, &place);
            for other in format::malformed_counters(5) {
                change_each_read(
                    &config,
                    counters,
                    |setup, machine| setup.requested(machine),
                    &place,
                    &other,
                    |number, is_once, outcome| {
                        let is_kept = has(&setup, &outcome.machine)[0];
                        if is_once || number >= to_authenticate {
                            assert!(is_kept, "read {number}, {is_once}, {other:?}: {config}");
                        }
                    },
                );
            }
        }
    }

    /// This is a limit, which is here so that a change to it is noticed. If the flash of
    /// either image gives a number that was not signed, an older image can be installed. It
    /// still has to be signed.
    #[test]
    fn a_changed_number_can_get_an_older_image_installed() {
        let counters = [5, 4, 0];
        for config in configs() {
            let setup = Setup::with_counters(&RustCode, &config, counters);
            let slots = config.slots();
            for (place, number) in [
                (Place::new(slots.primary(), &setup.old, 5), 3),
                (Place::new(slots.upgrade(), &setup.new, 4), 9),
            ] {
                let mut installed = Vec::new();
                change_each_read(
                    &config,
                    counters,
                    |setup, machine| setup.requested(machine),
                    &place,
                    &format::counter_bytes(number),
                    |number, is_once, outcome| {
                        if has(&setup, &outcome.machine)[1] {
                            installed.push((number, is_once));
                        }
                    },
                );
                println!("installed if changed in {installed:?}: {config}");
                assert!(!installed.is_empty());
            }
        }
    }

    /// The new image is refused if its counter is lower or malformed when it is read.
    #[test]
    fn a_changed_counter_of_the_new_image_can_only_refuse_it() {
        let counters = [5, 7, 0];
        for config in configs() {
            let setup = Setup::with_counters(&RustCode, &config, counters);
            let place = Place::new(config.slots().upgrade(), &setup.new, 7);
            let mut others = format::malformed_counters(7);
            others.push(format::counter_bytes(3));
            for other in others {
                let mut refused = 0;
                change_each_read(
                    &config,
                    counters,
                    |setup, machine| setup.requested(machine),
                    &place,
                    &other,
                    |_, _, mut outcome| {
                        refused += u32::from(has(&setup, &outcome.machine)[0]);
                        // Whatever happened, there is a signed image to start.
                        assert!(setup.system.boot(&mut outcome.machine).is_ok());
                    },
                );
                assert!(refused > 0);
            }
        }
    }
}

#[cfg(feature = "rollback-counter")]
mod counter {
    use sim::{CCode, CryptoFailure, with_crypto_failure};

    use super::*;

    const HIGHEST: u64 = 20;

    /// The old image runs, and nothing is requested.
    fn ordinary(value: u64) -> impl Fn(&Setup, &mut Machine) {
        move |setup, machine| {
            setup.system.load(machine, setup.old.data());
            machine.counter().sim().load(value);
            machine.counter().sim().set_highest(HIGHEST);
        }
    }

    /// The counter of the image in the primary slot changes while that is checked. If it is
    /// only wrong, nothing starts, or the right one is stored.
    #[test]
    fn a_counter_that_is_lower_malformed_or_too_high_is_never_stored() {
        let counters = [5, 0, 0];
        for config in configs() {
            let setup = Setup::with_counters(&RustCode, &config, counters);
            let place = Place::new(config.slots().primary(), &setup.old, 5);
            let mut others = format::malformed_counters(5);
            others.extend([2, HIGHEST as u8 + 1].map(format::counter_bytes));
            for other in others {
                change_each_read(
                    &config,
                    counters,
                    ordinary(3),
                    &place,
                    &other,
                    |number, _, mut outcome| {
                        let what = format!("read {number}, {other:?}: {config}");
                        let value = outcome.machine.counter().sim().inspect();
                        assert!(
                            value == 3 || (value == 5 && outcome.start.is_ok()),
                            "{what}"
                        );
                        // Nothing is lost.
                        let start = setup.system.boot(&mut outcome.machine);
                        assert_eq!(start, Ok(setup.old.start()), "{what}");
                        assert_eq!(outcome.machine.counter().sim().inspect(), 5, "{what}");
                    },
                );
            }
        }
    }

    /// The flash gives a higher number that was not signed, once what is signed was hashed. If
    /// that were stored, neither this image nor any other below that would ever start again.
    /// The number is only stored if a second check of the image gives the same one.
    #[test]
    fn a_higher_number_that_was_not_signed_is_not_stored() {
        let counters = [5, 0, 0];
        for config in configs() {
            let setup = Setup::with_counters(&RustCode, &config, counters);
            let place = Place::new(config.slots().primary(), &setup.old, 5);
            // The device allows the image, or does not.
            for before in [3, 7] {
                let mut started = 0;
                change_each_read(
                    &config,
                    counters,
                    ordinary(before),
                    &place,
                    &format::counter_bytes(9),
                    |number, _, mut outcome| {
                        let what = format!("read {number}, {before}: {config}");
                        let machine = &mut outcome.machine;
                        let value = machine.counter().sim().inspect();
                        assert!(value == before || (before, value) == (3, 5), "{what}");
                        started += u32::from(outcome.start.is_ok());
                        let expected = if before == 3 {
                            Ok(setup.old.start())
                        } else {
                            Err(Error::TooOld)
                        };
                        assert_eq!(setup.system.boot(machine), expected, "{what}");
                        assert_eq!(machine.counter().sim().inspect(), before.max(5), "{what}");
                    },
                );
                // An image that is too old can be started in that one boot, which is a limit.
                assert!(started > 0, "{config}");
            }
        }
    }

    /// The upgrade slot can say what it likes. The counter is only raised from the primary
    /// slot, so an older image can at most be swapped in. It is not started, and the next
    /// boot reverts it.
    #[test]
    fn a_changed_counter_in_the_upgrade_slot_is_never_stored() {
        let counters = [5, 4, 0];
        for config in configs() {
            let setup = Setup::with_counters(&RustCode, &config, counters);
            let place = Place::new(config.slots().upgrade(), &setup.new, 4);
            let mut others = format::malformed_counters(4);
            others.extend([9, HIGHEST as u8 + 1].map(format::counter_bytes));
            let mut swapped = 0;
            for other in others {
                let prepare = |setup: &Setup, machine: &mut Machine| {
                    ordinary(5)(setup, machine);
                    setup.requested(machine);
                };
                change_each_read(
                    &config,
                    counters,
                    prepare,
                    &place,
                    &other,
                    |number, _, mut outcome| {
                        let what = format!("read {number}, {other:?}: {config}");
                        let machine = &mut outcome.machine;
                        if setup.system.has(machine, setup.new.data()) {
                            swapped += 1;
                            assert_eq!(outcome.start, Err(Error::TooOld), "{what}");
                        } else {
                            assert_eq!(outcome.start, Ok(setup.old.start()), "{what}");
                        }
                        let start = setup.system.boot(machine);
                        assert_eq!(start, Ok(setup.old.start()), "{what}");
                        assert_eq!(machine.counter().sim().raises(), 0, "{what}");
                    },
                );
            }
            println!("{swapped} were swapped in: {config}");
            assert!(swapped > 0);
        }
    }

    /// Someone puts back all that the upgrade slot had while the new image was being
    /// tested, so that the marks ask for a revert to the old one.
    fn a_forged_revert_is_refused(code: Code) {
        for config in configs() {
            let setup = Setup::with_counters(code, &config, [5, 7, 0]);
            let mut machine = Machine::new(&config, 1, Unstable::Varying);
            setup.requested(&mut machine);
            assert_eq!(setup.boot(&mut machine), Ok(true));
            let slot = config.slots().upgrade();
            let unit = config.devices()[slot.device()].write_size();
            let kept: Vec<_> = (0..slot.size())
                .step_by(unit as usize)
                .map(|at| (at, machine.inspect(slot, at, unit).unwrap()))
                .collect();
            setup.system.confirm(&mut machine).unwrap();
            assert_eq!(setup.boot(&mut machine), Ok(true));
            assert_eq!(machine.counter().sim().inspect(), 7);
            // Without the counter, the same marks do revert it.
            for (value, is_new) in [(7, true), (5, false)] {
                for (at, data) in &kept {
                    machine.load_bytes(slot, *at, data);
                }
                machine.counter().sim().load(value);
                for _ in 0..2 {
                    assert_eq!(setup.boot(&mut machine), Ok(is_new), "{config}");
                }
            }
        }
    }

    upgrade_on_both! {
        a_forged_revert_is_refused,
        an_image_with_the_same_counter_is_installed,
    }

    fn an_image_with_the_same_counter_is_installed(code: Code) {
        for config in configs() {
            let setup = Setup::with_counters(code, &config, [5, 5, 0]);
            let mut machine = Machine::new(&config, 1, Unstable::Varying);
            machine.counter().sim().load(5);
            setup.requested(&mut machine);
            assert_eq!(setup.boot(&mut machine), Ok(true));
            assert_eq!(setup.boot(&mut machine), Ok(false));
            assert_eq!(machine.counter().sim().raises(), 0);
        }
    }

    /// The new image was confirmed, so this boot would raise the counter. The Rust cannot
    /// fail in this way.
    #[test]
    fn a_failure_of_psa_does_not_raise_the_counter() {
        for config in configs() {
            let setup = Setup::with_counters(&CCode, &config, [5, 7, 0]);
            for kind in CryptoFailure::ALL {
                for number in 0.. {
                    let mut machine = Machine::new(&config, 1, Unstable::Varying);
                    machine.counter().sim().load(5);
                    setup.requested(&mut machine);
                    assert_eq!(setup.boot(&mut machine), Ok(true));
                    setup.system.confirm(&mut machine).unwrap();
                    let boot = || setup.boot(&mut machine);
                    let Some(result) = with_crypto_failure(number, kind, boot) else {
                        assert!(number > 5);
                        break;
                    };
                    let what = format!("{kind:?}, call {number}, {result:?}: {config}");
                    assert!(matches!(result, Ok(true) | Err(Error::Crypto)), "{what}");
                    assert_eq!(machine.counter().sim().raises(), 0, "{what}");
                    // The next boot makes up for it.
                    assert_eq!(setup.boot(&mut machine), Ok(true), "{what}");
                    assert_eq!(machine.counter().sim().inspect(), 7, "{what}");
                }
            }
        }
    }
}
