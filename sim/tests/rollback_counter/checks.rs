// SPDX-License-Identifier: Apache-2.0

//! Which images can be started, and put in the primary slot, for each way to do that.

use sim::{Call, Calls, Config, Image, Machine, RustCode, Start, internals};
use suitboot::flash::Error;

use crate::setup::{Counter, Setup, configs, listed};
use crate::system::Code;

/// What a boot does with the image that is checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// It is in the primary slot, and there is no request.
    Ordinary,
    Install,
    /// The install was interrupted when the primary slot had parts of both images.
    Resume,
    Revert,
    /// The primary slot has an image that is damaged.
    Replace,
    /// The image in the primary slot is too old.
    ReplaceOld,
}

const KINDS: [Kind; 6] = [
    Kind::Ordinary,
    Kind::Install,
    Kind::Resume,
    Kind::Revert,
    Kind::Replace,
    Kind::ReplaceOld,
];

impl Kind {
    /// Whether a counter above the highest value is refused.
    fn is_new(self) -> bool {
        matches!(self, Kind::Install | Kind::Replace | Kind::ReplaceOld)
    }
}

/// The first is that of an image without a counter. The others include some that only
/// differ in the upper half, or where the lower half says the opposite.
const COUNTERS: [u64; 7] = [
    0,
    1,
    u32::MAX as u64,
    1 << 32,
    (1 << 32) + 1,
    2 << 32,
    u64::MAX,
];

/// A machine that is ready for the boot to test, where the counter of the device is still
/// 0.
struct Prepared {
    setup: Setup,
    machine: Machine,
    kind: Kind,
}

impl Prepared {
    /// `counter` is that of the image that is checked, and `other` that of the other one.
    fn new(code: Code, config: &Config, kind: Kind, counter: Counter, other: u64) -> Self {
        let is_old = matches!(kind, Kind::Ordinary | Kind::Revert);
        // Nothing before the boot to test may depend on the counters.
        let mut setup = Setup::new(code, config, [Ok(0), Ok(0)]);
        let mut machine = setup.requested();
        match kind {
            Kind::Ordinary => {
                machine = Machine::new(config, 1, simflash::Unstable::Varying);
                setup.system.load(&mut machine, setup.old.data());
            }
            Kind::Install | Kind::ReplaceOld => (),
            Kind::Replace => machine.corrupt(config.slots().primary(), 3, 1),
            Kind::Revert => assert_eq!(setup.system.boot(&mut machine), Ok(setup.new.start())),
            Kind::Resume => machine = interrupted(&setup),
        }
        let counters = if is_old {
            [counter, Ok(other)]
        } else {
            [Ok(other), counter]
        };
        setup.system.anchors = vec![
            listed(&setup.old, counters[0]),
            listed(&setup.new, counters[1]),
        ];
        Prepared {
            setup,
            machine,
            kind,
        }
    }

    /// The image that is checked, and the other one.
    fn images(&self) -> [&Image; 2] {
        let (old, new) = (&self.setup.old, &self.setup.new);
        if matches!(self.kind, Kind::Ordinary | Kind::Revert) {
            [old, new]
        } else {
            [new, old]
        }
    }

    fn boot(&mut self) -> (Result<Start, Error>, Calls) {
        boot(&self.setup, &mut self.machine)
    }

    fn value(&self) -> u64 {
        self.machine.counter().sim().inspect()
    }

    fn is_started(&self, start: &Result<Start, Error>, image: &Image) -> bool {
        let start = start.map(|start| self.setup.system.offset(&start));
        self.setup.is_started(&self.machine, start, image)
    }
}

/// Boot, and give all that was called.
pub fn boot(setup: &Setup, machine: &mut Machine) -> (Result<Start, Error>, Calls) {
    let system = &setup.system;
    let mut found = None;
    let result = machine.run(None, |machine| {
        let buffer = &mut system.buffer();
        found = Some(machine.record_boot(system.code, &system.anchors, buffer, None));
        Ok(())
    });
    assert_eq!(result, Ok(Ok(())));
    found.unwrap()
}

/// Every change to the flash, or to the counter.
fn changes(calls: &Calls) -> Vec<&Call> {
    let is_change = |call: &&Call| call.is_change() || matches!(call, Call::RaiseCounter(_));
    calls
        .iter()
        .map(|(call, _)| call)
        .filter(is_change)
        .collect()
}

/// A machine that lost power as soon as the primary slot had neither image.
fn interrupted(setup: &Setup) -> Machine {
    for limit in 0.. {
        let mut machine = setup.requested();
        let result = machine.run(Some(limit), |machine| {
            setup.system.boot(machine).map(|_| ())
        });
        assert_eq!(result, Ok(Err(Error::PowerLoss)));
        machine.board().restart(None);
        let has = |image: &Image| setup.system.has(&machine, image.data());
        // The operation is complete, so nothing is unstable.
        if limit % 4 == 3 && !has(&setup.old) && !has(&setup.new) {
            return machine;
        }
    }
    unreachable!()
}

/// Check one boot, and give what it did.
fn check(
    code: Code,
    config: &Config,
    kind: Kind,
    counter: u64,
    [value, highest]: [u64; 2],
) -> (Result<Start, Error>, Calls) {
    let what = format!("{kind:?} of {counter:#x} at {value:#x} up to {highest:#x}: {config}");
    let other = match kind {
        Kind::ReplaceOld => value - 1,
        _ => value,
    };
    let mut prepared = Prepared::new(code, config, kind, Ok(counter), other);
    prepared.machine.counter().sim().load(value);
    prepared.machine.counter().sim().set_highest(highest);
    let (start, calls) = prepared.boot();
    let [image, other] = prepared.images();

    // The counter is read before anything else is done.
    let counter_calls = &calls[..2];
    let expected = [
        (Call::ReadCounter, Ok(())),
        (Call::HighestCounter(highest), Ok(())),
    ];
    assert_eq!(counter_calls, expected, "{what}");
    let reads = calls.iter().filter(|(call, _)| *call == Call::ReadCounter);
    assert_eq!(reads.count(), 1, "{what}");

    let changes = changes(&calls);
    let is_allowed = counter >= value && !(kind.is_new() && counter > highest);
    if is_allowed {
        assert!(prepared.is_started(&start, image), "{what}: {start:?}");
    } else if matches!(kind, Kind::Install | Kind::Revert) {
        // The other one is still there, and the request is over.
        assert!(prepared.is_started(&start, other), "{what}: {start:?}");
        assert!(!changes.is_empty(), "{what}");
    } else {
        let expected = match kind {
            Kind::Ordinary | Kind::ReplaceOld => Error::TooOld,
            _ => Error::NotAuthenticated,
        };
        assert_eq!(start, Err(expected), "{what}");
        assert_eq!(changes, [] as [&Call; 0], "{what}");
    }

    // Only an ordinary boot raises it.
    let is_behind = kind == Kind::Ordinary && counter > value;
    let (raised, error) = match is_behind {
        true if counter > highest => (value, Some(Error::Device)),
        true => (counter, None),
        false => (value, None),
    };
    assert_eq!(prepared.value(), raised, "{what}");
    if let Ok(start) = start {
        assert_eq!(start.counter_error(), error, "{what}");
    }
    let raises = changes
        .iter()
        .filter(|call| matches!(call, Call::RaiseCounter(_)));
    assert_eq!(raises.count(), usize::from(raised != value), "{what}");
    if raised != value {
        assert_eq!(changes, [&Call::RaiseCounter(raised)], "{what}");
    }

    if kind == Kind::Resume && !is_allowed {
        // Nothing was lost by refusing it.
        prepared.machine.counter().sim().load(counter);
        let (start, _) = prepared.boot();
        assert!(prepared.is_started(&start, prepared.images()[0]), "{what}");
    }
    (start, calls)
}

/// Every pair of these, with the same calls to the flash and the counter in both
/// languages.
#[test]
fn a_lower_counter_than_that_of_the_device_is_refused() {
    let mut cases = Vec::new();
    for counter in COUNTERS {
        for value in COUNTERS {
            cases.push((counter, [value, u64::MAX]));
        }
    }
    // Above the highest value, and equal to it.
    for (counter, highest) in [
        (8, 7),
        (7, 7),
        (1 << 32, u32::MAX as u64),
        ((1 << 32) + 1, 1 << 32),
        (1 << 32, 1 << 32),
        (u64::MAX, u64::MAX - 1),
    ] {
        cases.push((counter, [3, highest]));
        cases.push((counter, [highest, highest]));
    }
    for config in configs() {
        for kind in KINDS {
            for &(counter, limits) in &cases {
                if kind == Kind::ReplaceOld && limits[0] == 0 {
                    // Nothing is lower than that.
                    continue;
                }
                let in_rust = check(&RustCode, &config, kind, counter, limits);
                if cfg!(c_upgrades) {
                    let in_c = check(&sim::CCode, &config, kind, counter, limits);
                    assert!(
                        in_rust == in_c,
                        "{kind:?} {counter:#x} {limits:x?}: {config}"
                    );
                }
            }
        }
    }
}

/// C can be given a check without a front end, which Rust cannot.
#[test]
fn a_check_without_a_front_end_is_refused_in_c() {
    let result = internals::check_without_numbers();
    assert_eq!(result, Err(Error::CommandRefused));
}

upgrade_on_both! {
    without_the_counter_nothing_is_done,
    an_image_with_a_counter_that_cannot_be_read_is_not_started,
}

/// There is then no way to tell whether an image is too old. The next boot goes on.
fn without_the_counter_nothing_is_done(code: Code) {
    for config in configs() {
        for kind in KINDS {
            for error in [Error::Device, Error::Crypto, Error::Ecc, Error::PowerLoss] {
                let mut prepared = Prepared::new(code, &config, kind, Ok(5), 4);
                let counter = prepared.machine.counter().sim().clone();
                counter.load(if kind == Kind::ReplaceOld { 5 } else { 4 });
                counter.fail_reads(Some(error));
                let (start, calls) = prepared.boot();
                assert_eq!(start, Err(error), "{kind:?}: {config}");
                assert_eq!(calls, [(Call::ReadCounter, Err(error))]);

                counter.fail_reads(None);
                let (start, _) = prepared.boot();
                let image = prepared.images()[0];
                assert!(prepared.is_started(&start, image), "{kind:?}: {config}");
            }
        }
    }
}

/// It is not known whether the image is too old, so it is neither started nor swapped in,
/// and the counter stays.
fn an_image_with_a_counter_that_cannot_be_read_is_not_started(code: Code) {
    for config in configs() {
        for kind in KINDS {
            for error in [Error::Device, Error::Crypto, Error::NotAuthenticated] {
                let what = format!("{kind:?} with {error:?}: {config}");
                let mut prepared = Prepared::new(code, &config, kind, Err(error), 4);
                let value = if kind == Kind::ReplaceOld { 5 } else { 4 };
                prepared.machine.counter().sim().load(value);
                let (start, calls) = prepared.boot();
                if matches!(kind, Kind::Install | Kind::Revert) {
                    let other = prepared.images()[1];
                    assert!(prepared.is_started(&start, other), "{what}");
                } else {
                    assert!(start.is_err(), "{what}");
                    assert_eq!(changes(&calls), [] as [&Call; 0], "{what}");
                }
                assert_eq!(prepared.value(), value, "{what}");
            }
        }
    }
}
