// SPDX-License-Identifier: Apache-2.0

//! An implementation that keeps a record of what it does, to compare it with the other.

use std::cell::RefCell;
use std::fmt::Debug;
use std::hash::{DefaultHasher, Hash, Hasher};

use sim::{Calls, Implementation, RustCode, Slots, Start, Stats, Trailers, TrustAnchor, record};
use suitboot::flash::{Error, Flash};
use suitboot::swap::Direction;
use suitboot::table::Sizes;

use crate::system::Code;

/// Run a search. In C, this also runs it in Rust, and checks that both do the same, with
/// the same calls to the flash.
pub fn search(code: Code, run: impl Fn(Code) -> Stats) -> Stats {
    if code.name() == RustCode.name() {
        return run(code);
    }
    // This is never freed, as the code under test has to be static. It is small.
    let [c, rust] = [code, &RustCode].map(|code| &*Box::leak(Box::new(Watched::new(code))));
    let stats = run(c);
    assert_eq!(stats, run(rust));
    c.assert_same(rust);
    stats
}

/// Notes the calls to the flash of everything that a system does with an upgrade, and the
/// results.
struct Watched {
    code: Code,
    /// What was done, and a hash of all the calls and the result. All of the calls would
    /// be too much to keep.
    log: RefCell<Vec<(&'static str, u64)>>,
}

impl Watched {
    fn new(code: Code) -> Self {
        Watched {
            code,
            log: RefCell::default(),
        }
    }

    fn watch<R>(
        &self,
        what: &'static str,
        devices: &mut [&mut dyn Flash],
        run: impl FnOnce(&mut [&mut dyn Flash]) -> Result<R, Error>,
    ) -> Result<R, Error>
    where
        Result<R, Error>: Debug,
    {
        let devices = devices.iter_mut().map(|flash| &mut **flash as _).collect();
        let (result, calls) = record(devices, None, run);
        self.note(what, &result, &calls);
        result
    }

    fn note(&self, what: &'static str, result: &impl Debug, calls: &Calls) {
        let mut hasher = DefaultHasher::new();
        for (call, result) in calls {
            call.hash(&mut hasher);
            result.err().map(|error| error as u8).hash(&mut hasher);
        }
        format!("{result:?}").hash(&mut hasher);
        self.log.borrow_mut().push((what, hasher.finish()));
    }

    /// Check that the other one did the same.
    fn assert_same(&self, other: &Self) {
        let (log, others) = (self.log.borrow(), other.log.borrow());
        for (index, (one, other)) in log.iter().zip(&*others).enumerate() {
            assert_eq!(one, other, "call {index} is not the same in both");
        }
        assert_eq!(log.len(), others.len());
        assert!(!log.is_empty());
    }
}

impl Implementation for Watched {
    fn name(&self) -> &'static str {
        self.code.name()
    }

    fn trailers(&self, devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<Trailers, Error> {
        self.code.trailers(devices, slots)
    }

    fn minimum_buffer(&self, devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<u32, Error> {
        self.code.minimum_buffer(devices, slots)
    }

    fn write_table(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        sizes: Sizes,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        self.code.write_table(devices, slots, sizes, buffer)
    }

    fn check_table(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<Sizes, Error> {
        self.code.check_table(devices, slots, buffer)
    }

    fn swap(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        direction: Direction,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        self.code.swap(devices, slots, direction, buffer)
    }

    #[cfg(feature = "rollback-counter")]
    fn boot_with_counter(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        accepted: &[TrustAnchor],
        counter: &mut dyn suitboot::counter::SecurityCounter,
        buffer: &mut [u8],
    ) -> Result<Start, Error> {
        let devices = devices.iter_mut().map(|flash| &mut **flash as _).collect();
        let (result, calls) =
            sim::record_with_counter(devices, counter, None, |devices, counter| {
                self.code
                    .boot_with_counter(devices, slots, accepted, counter, buffer)
            });
        self.note("boot", &result, &calls);
        result
    }

    #[cfg(not(feature = "rollback-counter"))]
    fn boot(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        accepted: &[TrustAnchor],
        buffer: &mut [u8],
    ) -> Result<Start, Error> {
        self.watch("boot", devices, |devices| {
            self.code.boot(devices, slots, accepted, buffer)
        })
    }

    fn request(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        self.watch("request", devices, |devices| {
            self.code.request(devices, slots, buffer)
        })
    }

    fn confirm(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        self.watch("confirm", devices, |devices| {
            self.code.confirm(devices, slots, buffer)
        })
    }

    fn clean_up(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        self.watch("clean_up", devices, |devices| {
            self.code.clean_up(devices, slots, buffer)
        })
    }
}
